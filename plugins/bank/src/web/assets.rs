//! Asset browsers (OCI, Generic Artifacts, Releases, Git LFS) and Store Path Detail modal for `bank`.

use super::{PUBLIC_URL, fmt_when, store_path_parts};
use crate::protocol::{CacheSummary, PatchArtifactReq, PutPinReq, PutReleaseRefReq};
use crate::state::{BankStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_count};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon, SkeletonRows},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone, routes::encode_segment};

fn encode_path_for_url(path: &str) -> String {
    path.trim_start_matches('/')
        .split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn short_digest(s: &str, len: usize) -> String {
    if s.len() <= len {
        s.to_owned()
    } else {
        format!("{}…", &s[..len])
    }
}

#[component]
pub(crate) fn PathDetailModal(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    mut inspect_path: Signal<Option<String>>,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut history = use_signal(Vec::<String>::new);
    let mut quick_pin_open = use_signal(|| false);
    let mut pin_name = use_signal(String::new);

    let target_opt = inspect_path();
    let cname = cache.name.clone();
    let t_load = transport.clone();
    use_resource(move || {
        let path = inspect_path();
        let client = t_load.clone();
        let c_arg = cname.clone();
        async move {
            quick_pin_open.set(false);
            if let Some(sp) = path {
                {
                    let mut live = store.write();
                    live.path_detail = LoadState::Loading;
                    live.nar_ls = LoadState::Idle;
                }
                let mut st = BankStore::default();
                st.load_path_detail(&client, c_arg, sp).await;
                store.write().path_detail = st.path_detail;
            } else {
                history.set(Vec::new());
                let mut live = store.write();
                live.path_detail = LoadState::Idle;
                live.nar_ls = LoadState::Idle;
            }
        }
    });

    let Some(active_sp) = target_opt else {
        return rsx! {};
    };

    let current = store.read().clone();

    rsx! {
        halo_plugin::kit::ModalLayer {
                label: "Store path details",
                on_close: move |_| inspect_path.set(None),
            div {
                class: "modal-card modal-wide",
                onclick: move |e| e.stop_propagation(),
                div { class: "modal-head",
                    div { class: "modal-title-group",
                        if !history().is_empty() {
                            button {
                                r#type: "button",
                                class: "ghost small",
                                onclick: move |_| {
                                    if let Some(prev) = history.write().pop() {
                                        inspect_path.set(Some(prev));
                                    }
                                },
                                "← Back"
                            }
                        }
                        Icon { name: "paths".to_owned(), size: 18 }
                        strong { "Store Path Inspector" }
                    }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| inspect_path.set(None),
                        Icon { name: "x".to_owned(), size: 14 }
                        "Close"
                    }
                }
                match &current.path_detail {
                    LoadState::Idle | LoadState::Loading => rsx! {
                        SkeletonRows { count: 4 }
                    },
                    LoadState::Error(err) => rsx! {
                        div { class: "flash fail", "{err}" }
                    },
                    LoadState::Ready(d) => {
                        let savings_pct = if d.nar_size > 0 && d.compressed_size > 0 && d.compressed_size < d.nar_size {
                            Some(((1.0 - (d.compressed_size as f64 / d.nar_size as f64)) * 100.0).round() as u64)
                        } else {
                            None
                        };
                        let narinfo_href = if d.is_public {
                            format!("{PUBLIC_URL}/{}/{}.narinfo", encode_segment(&d.cache), d.hash)
                        } else {
                            format!("/bff/v1/bank/caches/{}/narinfo/{}", encode_segment(&d.cache), d.hash)
                        };
                        let nar_href = if d.is_public {
                            format!("{PUBLIC_URL}/{}/nar/{}.nar", encode_segment(&d.cache), d.hash)
                        } else {
                            format!("/bff/v1/bank/caches/{}/nar/{}", encode_segment(&d.cache), d.hash)
                        };
                        let default_pin_name = if !d.system.is_empty() {
                            format!("{}-{}", d.name, d.system)
                        } else {
                            d.name.clone()
                        };
                        let default_pin_for_btn = default_pin_name.clone();
                        let sp_copy = d.store_path.clone();
                        let c_pin = transport.clone();
                        let pin_cache = d.cache.clone();
                        let pin_sp = d.store_path.clone();

                        rsx! {
                            div { class: "detail-path-bar",
                                code { "{d.store_path}" }
                                CopyButton { text: sp_copy, title: "Copy store path".to_owned() }
                            }
                            div { class: "detail-actions",
                                a { class: "btn small", href: "{narinfo_href}", target: "_blank", rel: "noopener",
                                    Icon { name: "file-text".to_owned(), size: 14 }
                                    "Download .narinfo"
                                }
                                a { class: "btn small", href: "{nar_href}", target: "_blank", rel: "noopener",
                                    Icon { name: "download".to_owned(), size: 14 }
                                    "Download .nar"
                                }
                                {
                                    let c_ls = transport.clone();
                                    let ls_cache = d.cache.clone();
                                    let ls_hash = d.hash.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "ghost small",
                                            onclick: move |_| {
                                                let client = c_ls.clone();
                                                let cn = ls_cache.clone();
                                                let h = ls_hash.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    st.load_nar_ls(&client, cn, h).await;
                                                    store.write().nar_ls = st.nar_ls;
                                                });
                                            },
                                            Icon { name: "file-text".to_owned(), size: 14 }
                                            "Inspect files (.ls)"
                                        }
                                    }
                                }
                                if is_admin {
                                    button {
                                        r#type: "button",
                                        class: "ghost small",
                                        onclick: move |_| {
                                            if !quick_pin_open() && pin_name().is_empty() {
                                                pin_name.set(default_pin_for_btn.clone());
                                            }
                                            quick_pin_open.set(!quick_pin_open());
                                        },
                                        Icon { name: "pin".to_owned(), size: 14 }
                                        "Quick pin"
                                    }
                                }
                            }
                            if is_admin && quick_pin_open() {
                                div { class: "quick-pin-box",
                                    input {
                                        placeholder: "pin name (e.g. app-x86_64-linux)",
                                        value: "{pin_name}",
                                        oninput: move |e| pin_name.set(e.value()),
                                    }
                                    button {
                                        r#type: "button",
                                        class: "small",
                                        onclick: move |_| {
                                            let client = c_pin.clone();
                                            let req = PutPinReq {
                                                cache: pin_cache.clone(),
                                                name: pin_name().trim().to_owned(),
                                                store_path: pin_sp.clone(),
                                            };
                                            let sp_reload = pin_sp.clone();
                                            let c_reload = pin_cache.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.put_pin(&client, req).await {
                                                    Ok(res) => {
                                                        quick_pin_open.set(false);
                                                        st.load_path_detail(&client, c_reload, sp_reload).await;
                                                        on_flash.call(Flash::success(res.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Save pin"
                                    }
                                }
                            }
                            div { class: "kpis compact-kpis",
                                div { class: "kpi",
                                    span { class: "label", "Uncompressed NAR" }
                                    span { class: "val", "{format_bytes(d.nar_size)}" }
                                    span { class: "sub", "{d.num_chunks} chunk(s)" }
                                }
                                div { class: "kpi",
                                    span { class: "label", "Stored chunks" }
                                    span { class: "val",
                                        if d.compressed_size > 0 { "{format_bytes(d.compressed_size)}" } else { "—" }
                                    }
                                    span { class: "sub",
                                        if let Some(pct) = savings_pct {
                                            Badge { label: format!("{pct}% saved ({})", if d.compression.is_empty() { "compressed" } else { &d.compression }), tone: StatusTone::Ok }
                                        } else if !d.compression.is_empty() {
                                            "{d.compression}"
                                        } else {
                                            "no chunk stats"
                                        }
                                    }
                                }
                                div { class: "kpi",
                                    span { class: "label", "Closure" }
                                    span { class: "val",
                                        if d.closure_size_bytes > 0 {
                                            "{format_bytes(d.closure_size_bytes)}"
                                        } else {
                                            "{d.references.len()} → / ← {d.referrers.len()}"
                                        }
                                    }
                                    span { class: "sub",
                                        if d.closure_count > 0 {
                                            "{d.closure_count} path(s) · {d.references.len()} refs / {d.referrers.len()} referrers"
                                        } else {
                                            "refs / referrers"
                                        }
                                    }
                                }
                                if d.download_count > 0 {
                                    div { class: "kpi",
                                        span { class: "label", "Downloads" }
                                        span { class: "val", "{format_count(d.download_count)}" }
                                        span { class: "sub", "{d.chunk_sharing_count} shared chunk(s)" }
                                    }
                                }
                            }
                            dl { class: "detail-grid",
                                dt { "Hash" }
                                dd { code { "{d.hash}" } }
                                dt { "NAR hash" }
                                dd { code { if d.nar_hash.is_empty() { "—" } else { "{d.nar_hash}" } } }
                                dt { "System" }
                                dd { if d.system.is_empty() { "—" } else { "{d.system}" } }
                                dt { "Deriver" }
                                dd { code { "{d.deriver.as_deref().unwrap_or(\"—\")}" } }
                                dt { "CA" }
                                dd { code { "{d.ca.as_deref().unwrap_or(\"—\")}" } }
                                dt { "Uploaded by" }
                                dd { "{d.created_by.as_deref().unwrap_or(\"—\")}" }
                                dt { "Created" }
                                dd { "{fmt_when(Some(&d.created_at))}" }
                                dt { "Last accessed" }
                                dd { "{fmt_when(d.last_accessed_at.as_deref())}" }
                                dt { "Held by pins" }
                                dd {
                                    if d.held_by_pins.is_empty() {
                                        span { class: "mute", "none" }
                                    } else {
                                        div { class: "holders",
                                            for h in &d.held_by_pins {
                                                span { class: "holder", "pin: {h}" }
                                            }
                                        }
                                    }
                                }
                                if !d.sigs.is_empty() {
                                    dt { "Signatures" }
                                    dd {
                                        div { class: "sig-list",
                                            for s in &d.sigs {
                                                code { "{s}" }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "split-2", style: "margin-top: 14px;",
                                div { class: "closure-panel",
                                    h4 { "References ({d.references.len()})" }
                                    if d.references.is_empty() {
                                        p { class: "mute", "No outgoing references." }
                                    } else {
                                        ul { class: "closure-list",
                                            for r in &d.references {
                                                {
                                                    let full = if r.starts_with('/') {
                                                        r.clone()
                                                    } else {
                                                        format!("/nix/store/{r}")
                                                    };
                                                    let (rname, rhash) = store_path_parts(&full);
                                                    let target = full.clone();
                                                    let prev_sp = active_sp.clone();
                                                    rsx! {
                                                        li {
                                                            a {
                                                                href: "#",
                                                                title: "{full}",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    history.write().push(prev_sp.clone());
                                                                    quick_pin_open.set(false);
                                                                    inspect_path.set(Some(target.clone()));
                                                                },
                                                                span { "{rname}" }
                                                                small { "{rhash}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                div { class: "closure-panel",
                                    h4 { "Referrers ({d.referrers.len()})" }
                                    if d.referrers.is_empty() {
                                        p { class: "mute", "No reverse dependencies in this cache." }
                                    } else {
                                        ul { class: "closure-list",
                                            for r in &d.referrers {
                                                {
                                                    let (rname, rhash) = store_path_parts(r);
                                                    let target = r.clone();
                                                    let prev_sp = active_sp.clone();
                                                    rsx! {
                                                        li {
                                                            a {
                                                                href: "#",
                                                                title: "{r}",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    history.write().push(prev_sp.clone());
                                                                    quick_pin_open.set(false);
                                                                    inspect_path.set(Some(target.clone()));
                                                                },
                                                                span { "{rname}" }
                                                                small { "{rhash}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            match &current.nar_ls {
                                LoadState::Loading => rsx! { div { style: "margin-top: 14px;", SkeletonRows { count: 2 } } },
                                LoadState::Error(err) => rsx! { div { class: "flash warn", style: "margin-top: 14px;", "NAR listing unavailable: {err}" } },
                                LoadState::Ready(ls_doc) => {
                                    let pretty_ls = serde_json::to_string_pretty(ls_doc)
                                        .unwrap_or_else(|_| ls_doc.to_string());
                                    rsx! {
                                        div { style: "margin-top: 14px;",
                                            h4 { style: "margin: 0 0 6px;", "NAR file listing (.ls)" }
                                            div { class: "cmd",
                                                CopyButton { text: pretty_ls.clone(), title: "Copy .ls JSON".to_owned() }
                                                pre { "{pretty_ls}" }
                                            }
                                        }
                                    }
                                }
                                LoadState::Idle => rsx! {},
                            }
                            if let Some(raw) = &d.raw_narinfo {
                                div { style: "margin-top: 14px;",
                                    h4 { style: "margin: 0 0 6px;", "Raw .narinfo" }
                                    div { class: "cmd",
                                        CopyButton { text: raw.clone(), title: "Copy .narinfo".to_owned() }
                                        pre { "{raw}" }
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

#[component]
pub(crate) fn CacheOciTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut loaded_cache = use_signal(String::new);
    let mut inspect_modal = use_signal(|| Option::<(String, String)>::None);

    let cname = cache.name.clone();
    let t_eff = transport.clone();
    use_effect(move || {
        if loaded_cache() != cname {
            loaded_cache.set(cname.clone());
            let client = t_eff.clone();
            let cn = cname.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_oci(&client, cn).await;
                store.write().oci_listing = st.oci_listing;
            });
        }
    });

    let current = store.read().clone();
    let host = PUBLIC_URL
        .trim_start_matches("https://")
        .trim_start_matches("http://");

    rsx! {
        match &current.oci_listing {
            LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(listing) => {
                if listing.repos.is_empty() {
                    rsx! {
                        EmptyState {
                            icon: "box".to_owned(),
                            title: "No OCI images in this cache".to_owned(),
                            hint: format!("Push images to {host}/{}/<repo>:<tag>", cache.name),
                        }
                    }
                } else {
                    rsx! {
                        for repo in &listing.repos {
                            section { class: "set",
                                h3 {
                                    Icon { name: "box".to_owned(), size: 15 }
                                    "{repo.name}"
                                    span { class: "note", "{repo.manifests.len()} manifest(s) · {format_bytes(repo.total_bytes)}" }
                                }
                                div {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "Tags / Digest" }
                                                th { "Media type" }
                                                th { class: "num", "Layers" }
                                                th { class: "num", "Size" }
                                                th { "Pushed" }
                                                th { "" }
                                            }
                                        }
                                        tbody {
                                            for m in &repo.manifests {
                                                {
                                                    let primary_ref = m
                                                        .tags
                                                        .first()
                                                        .cloned()
                                                        .unwrap_or_else(|| m.digest.clone());
                                                    let r_open = repo.name.clone();
                                                    let ref_open = primary_ref.clone();
                                                    let c_open = transport.clone();
                                                    let cn_open = cache.name.clone();
                                                    let r_del = repo.name.clone();
                                                    let ref_del = primary_ref.clone();
                                                    let c_del = transport.clone();
                                                    let cn_del = cache.name.clone();
                                                    let pull_cmd = format!(
                                                        "docker pull {host}/{}/{}{}",
                                                        cache.name,
                                                        repo.name,
                                                        if primary_ref.starts_with("sha256:") {
                                                            format!("@{primary_ref}")
                                                        } else {
                                                            format!(":{primary_ref}")
                                                        }
                                                    );
                                                    rsx! {
                                                        tr {
                                                            td { "data-label": "Tags / digest",
                                                                div { class: "path-cell",
                                                                    div { class: "chips",
                                                                        for tag in &m.tags {
                                                                            {
                                                                                let rt = repo.name.clone();
                                                                                let tg = tag.clone();
                                                                                let ct = transport.clone();
                                                                                let cnt = cache.name.clone();
                                                                                rsx! {
                                                                                    a {
                                                                                        class: "chip",
                                                                                        href: "#",
                                                                                        onclick: move |e| {
                                                                                            e.prevent_default();
                                                                                            let client = ct.clone();
                                                                                            let cname = cnt.clone();
                                                                                            let r = rt.clone();
                                                                                            let t = tg.clone();
                                                                                            inspect_modal.set(Some((r.clone(), t.clone())));
                                                                                            spawn(async move {
                                                                                                let mut st = store.read().clone();
                                                                                                st.inspect_oci_manifest(&client, cname, r, t).await;
                                                                                                store.write().oci_inspect = st.oci_inspect;
                                                                                            });
                                                                                        },
                                                                                        "{tag}"
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        if let Some(subj) = &m.subject_digest {
                                                                            Badge { label: format!("referrer -> {}", short_digest(subj, 16)), tone: StatusTone::Ok }
                                                                        }
                                                                    }
                                                                    a {
                                                                        href: "#",
                                                                        class: "mono-link",
                                                                        onclick: move |e| {
                                                                            e.prevent_default();
                                                                            let client = c_open.clone();
                                                                            let cname = cn_open.clone();
                                                                            let r = r_open.clone();
                                                                            let rf = ref_open.clone();
                                                                            inspect_modal.set(Some((r.clone(), rf.clone())));
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                st.inspect_oci_manifest(&client, cname, r, rf).await;
                                                                                store.write().oci_inspect = st.oci_inspect;
                                                                            });
                                                                        },
                                                                        small { "{short_digest(&m.digest, 24)}" }
                                                                    }
                                                                }
                                                            }
                                                            td { "data-label": "Media type", code { class: "tiny-code", "{m.media_type}" } }
                                                            td { "data-label": "Layers", class: "num", "{m.layer_count}" }
                                                            td { "data-label": "Size", class: "num", "{format_bytes(m.size_bytes)}" }
                                                            td { "data-label": "Pushed", class: "mute", "{fmt_when(Some(&m.created_at))}" }
                                                            td { "data-label": "", class: "num",
                                                                div { class: "row-actions",
                                                                    CopyButton { text: pull_cmd, title: "Copy docker pull command".to_owned() }
                                                                    if is_admin {
                                                                        ConfirmButton {
                                                                            label: "Delete".to_owned(),
                                                                            on_confirm: move |_| {
                                                                                let client = c_del.clone();
                                                                                let cname = cn_del.clone();
                                                                                let r = r_del.clone();
                                                                                let rf = ref_del.clone();
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.delete_oci_manifest(&client, cname, r, rf).await {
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
                            }
                        }
                    }
                }
            }
        }
        if let Some((insp_repo, insp_ref)) = inspect_modal() {
            halo_plugin::kit::ModalLayer {
                label: "Image details",
                on_close: move |_| inspect_modal.set(None),
                div {
                    class: "modal-card modal-wide",
                    onclick: move |e| e.stop_propagation(),
                    div { class: "modal-head",
                        div { class: "modal-title-group",
                            Icon { name: "box".to_owned(), size: 18 }
                            strong { "{insp_repo}:{insp_ref}" }
                        }
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| inspect_modal.set(None),
                            Icon { name: "x".to_owned(), size: 14 }
                            "Close"
                        }
                    }
                    match &current.oci_inspect {
                        LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
                        LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
                        LoadState::Ready(info) => {
                            let pretty = serde_json::to_string_pretty(&info.manifest_json)
                                .unwrap_or_else(|_| info.manifest_json.to_string());
                            rsx! {
                                dl { class: "detail-grid",
                                    dt { "Digest" }
                                    dd {
                                        code { "{info.digest}" }
                                        CopyButton { text: info.digest.clone(), title: "Copy digest".to_owned() }
                                    }
                                    dt { "Media type" }
                                    dd { code { "{info.media_type}" } }
                                }
                                h4 { style: "margin: 14px 0 6px;", "OCI v1.1 Referrers ({info.referrers.len()})" }
                                if info.referrers.is_empty() {
                                    p { class: "mute", "No attached signatures, SBOMs, or provenance referrers." }
                                } else {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "Artifact type" }
                                                th { "Digest" }
                                                th { class: "num", "Size" }
                                                th { "Annotations" }
                                            }
                                        }
                                        tbody {
                                            for rf in &info.referrers {
                                                tr {
                                                    td { "data-label": "Artifact type",
                                                        Badge {
                                                            label: rf.artifact_type.clone().unwrap_or_else(|| rf.media_type.clone()),
                                                            tone: StatusTone::Ok,
                                                        }
                                                    }
                                                    td { "data-label": "Digest", code { "{short_digest(&rf.digest, 22)}" } }
                                                    td { "data-label": "Size", class: "num", "{format_bytes(rf.size_bytes)}" }
                                                    td { "data-label": "Annotations",
                                                        if rf.annotations.is_empty() {
                                                            span { class: "mute", "—" }
                                                        } else {
                                                            div { class: "holders",
                                                                for (k, v) in &rf.annotations {
                                                                    span { class: "holder", "{k}={v}" }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if !info.attestations.is_empty() {
                                    h4 { style: "margin: 14px 0 6px;", "Attestations ({info.attestations.len()})" }
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "Status" }
                                                th { "Artifact type" }
                                                th { "Detail" }
                                            }
                                        }
                                        tbody {
                                            for att in &info.attestations {
                                                tr {
                                                    td { "data-label": "Status",
                                                        Badge {
                                                            label: att.verification_status.clone(),
                                                            tone: if att.verified { StatusTone::Ok } else { StatusTone::Warn },
                                                        }
                                                    }
                                                    td { "data-label": "Artifact type", code { "{att.artifact_type}" } }
                                                    td { "data-label": "Detail", class: "mute", "{att.verification_detail}" }
                                                }
                                            }
                                        }
                                    }
                                }
                                h4 { style: "margin: 14px 0 6px;", "Manifest JSON" }
                                div { class: "cmd",
                                    CopyButton { text: pretty.clone(), title: "Copy manifest JSON".to_owned() }
                                    pre { "{pretty}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn CacheArtifactsTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut prefix_f = use_signal(String::new);
    let mut kind_f = use_signal(String::new);
    let mut platform_f = use_signal(String::new);

    let mut up_path = use_signal(String::new);
    let mut up_kind = use_signal(|| "file".to_owned());
    let mut up_platform = use_signal(String::new);
    let mut up_ttl = use_signal(String::new);
    let mut up_immutable = use_signal(|| false);
    let mut up_fname = use_signal(String::new);
    let mut up_bytes = use_signal(|| Option::<Vec<u8>>::None);
    let mut uploading = use_signal(|| false);

    let cname = cache.name.clone();
    let client = transport.clone();
    let mut run_filter = use_resource(move || {
        let c = client.clone();
        let name = cname.clone();
        let prefix = prefix_f.peek().trim().to_owned();
        let kind = kind_f.peek().trim().to_owned();
        let platform = platform_f.peek().trim().to_owned();
        async move {
            store.write().cache_artifacts = LoadState::Loading;
            let mut st = BankStore::default();
            st.load_cache_artifacts(
                &c,
                name,
                (!prefix.is_empty()).then_some(prefix),
                (!kind.is_empty()).then_some(kind),
                (!platform.is_empty()).then_some(platform),
            )
            .await;
            store.write().cache_artifacts = st.cache_artifacts;
        }
    });
    let current = store.read().clone();

    rsx! {
        div { class: "toolbar",
            div { class: "joined",
                input {
                    aria_label:"Artifact prefix",placeholder: "Prefix (e.g. ci/ or tools/)…",
                    value: "{prefix_f}",
                    oninput: move |e| prefix_f.set(e.value()),
                    onkeydown: move |e| {
                        if e.key() == Key::Enter {
                            run_filter.restart();
                        }
                    },
                }
                button {
                    r#type: "button",
                    class: "ghost",
                    aria_label:"Filter artifacts",onclick: move |_| run_filter.restart(),
                    Icon { name: "search".to_owned(), size: 15 }
                }
            }
            select {
                value: "{kind_f}",
                onchange: move |e| {
                    kind_f.set(e.value());
                    run_filter.restart();
                },
                option { value: "", "All kinds" }
                option { value: "file", "file" }
                option { value: "ci", "ci" }
                option { value: "release", "release" }
            }
            input {
                style: "max-width: 170px;",
                aria_label:"Platform",placeholder: "Platform filter…",
                onkeydown:move |e|if e.key()==Key::Enter{run_filter.restart();},
                value: "{platform_f}",
                oninput: move |e| platform_f.set(e.value()),
            }
            if is_admin {
                details { class: "reveal",
                    summary {
                        Icon { name: "push".to_owned(), size: 15 }
                        "Upload file"
                    }
                    div { class: "panel",
                        div { class: "stack",
                            div { class: "fields",
                                label { "file" }
                                input {
                                    r#type: "file",
                                    onchange: move |evt| {
                                        let files = evt.files();
                                        if let Some(file) = files.into_iter().next() {
                                            let fname = file.name();
                                            if up_path().is_empty() {
                                                up_path.set(fname.clone());
                                            }
                                            up_fname.set(fname);
                                            spawn(async move {
                                                match file.read_bytes().await {
                                                    Ok(bytes) => up_bytes.set(Some(bytes.to_vec())),
                                                    Err(e) => on_flash.call(Flash::error(format!("read failed: {e}"))),
                                                }
                                            });
                                        } else {
                                            up_fname.set(String::new());
                                            up_bytes.set(None);
                                        }
                                    },
                                }
                                label { "remote path" }
                                input { placeholder: "e.g. tools/mybin.tar.zst", value: "{up_path}", oninput: move |e| up_path.set(e.value()) }
                                label { "kind" }
                                input { placeholder: "file", value: "{up_kind}", oninput: move |e| up_kind.set(e.value()) }
                                label { "platform" }
                                input { placeholder: "optional (e.g. x86_64-linux)", value: "{up_platform}", oninput: move |e| up_platform.set(e.value()) }
                                label { "TTL" }
                                input { placeholder: "optional (e.g. 30d, 12h)", value: "{up_ttl}", oninput: move |e| up_ttl.set(e.value()) }
                                label { "immutable" }
                                label { style: "display:inline-flex;align-items:center;gap:8px;",
                                    input {
                                        r#type: "checkbox",
                                        checked: up_immutable(),
                                        onchange: move |e| up_immutable.set(e.checked()),
                                    }
                                    span { "Prevent overwrite without explicit delete" }
                                }
                            }
                            div { class: "actions",
                                {
                                    let c = transport.clone();
                                    let cn = cache.name.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            disabled: uploading(),
                                            onclick: move |_| {
                                                let Some(bytes) = up_bytes() else {
                                                    on_flash.call(Flash::error("choose a file to upload"));
                                                    return;
                                                };
                                                uploading.set(true);
                                                let client = c.clone();
                                                let cname = cn.clone();
                                                let rpath = up_path();
                                                let fname = up_fname();
                                                let k = up_kind();
                                                let pl = up_platform();
                                                let ttl = up_ttl();
                                                let imm = up_immutable();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.upload_artifact(&client, cname, rpath, fname, bytes, k, pl, ttl, imm).await {
                                                        Ok(res) => {
                                                            up_path.set(String::new());
                                                            up_fname.set(String::new());
                                                            up_bytes.set(None);
                                                            on_flash.call(Flash::success(res.message));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                    uploading.set(false);
                                                });
                                            },
                                            if uploading() { "Uploading…" } else { "Upload artifact" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        match &current.cache_artifacts {
            LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(items) => {
                if items.is_empty() {
                    rsx! {
                        EmptyState {
                            icon: "file".to_owned(),
                            title: "No generic artifacts match this filter".to_owned(),
                            hint: format!("Upload via UI or `bank artifact push home:{} <remote-path> <file>`", cache.name),
                        }
                    }
                } else {
                    rsx! {
                        section { class: "set",
                            h3 {
                                "Artifacts"
                                span { class: "note", "{items.len()} item(s)" }
                            }
                            div {
                                table { class: "record-table",
                                    thead {
                                        tr {
                                            th { "Path" }
                                            th { "Badges" }
                                            th { "Checksums" }
                                            th { class: "num", "Size" }
                                            th { "Created" }
                                            th { "" }
                                        }
                                    }
                                    tbody {
                                        for a in items {
                                            {
                                                let dl_href = format!(
                                                    "/bff/v1/bank/caches/{}/files/{}",
                                                    encode_segment(&cache.name),
                                                    encode_path_for_url(&a.path)
                                                );
                                                let apath = a.path.clone();
                                                let cn = cache.name.clone();
                                                let c_del = transport.clone();
                                                rsx! {
                                                    tr {
                                                        td { "data-label": "Path",
                                                            div { class: "path-cell",
                                                                a { href: "{dl_href}", target: "_blank", rel: "noopener", class: "pname", "{a.path}" }
                                                                small {
                                                                    "{a.content_type}"
                                                                    if let Some(pl) = &a.platform { " · {pl}" }
                                                                    if let Some(by) = &a.created_by { " · by {by}" }
                                                                }
                                                            }
                                                        }
                                                        td { "data-label": "Badges",
                                                            div { class: "chips",
                                                                Badge { label: a.kind.clone(), tone: StatusTone::None }
                                                                if a.immutable {
                                                                    Badge { label: "immutable", tone: StatusTone::Ok }
                                                                }
                                                                if a.yanked {
                                                                    Badge { label: "yanked", tone: StatusTone::Fail }
                                                                }
                                                                if a.download_count > 0 {
                                                                    span { class: "chip", "{format_count(a.download_count)} dl" }
                                                                }
                                                                if let Some(exp) = &a.expires_at {
                                                                    Badge { label: format!("exp {}", fmt_when(Some(exp))), tone: StatusTone::Warn }
                                                                }
                                                                if let Some(sig) = &a.signature {
                                                                    span { class: "pill ok", title: "{sig}", "signed" }
                                                                }
                                                            }
                                                        }
                                                        td { "data-label": "Checksums",
                                                            div { class: "hash-pills",
                                                                if !a.sha256.is_empty() {
                                                                    span { class: "hash-pill", title: "SHA-256: {a.sha256}",
                                                                        code { "sha256:{short_digest(&a.sha256, 10)}" }
                                                                        CopyButton { text: a.sha256.clone(), title: "Copy SHA-256".to_owned() }
                                                                    }
                                                                }
                                                                if !a.blake3.is_empty() {
                                                                    span { class: "hash-pill", title: "BLAKE3: {a.blake3}",
                                                                        code { "b3:{short_digest(&a.blake3, 10)}" }
                                                                        CopyButton { text: a.blake3.clone(), title: "Copy BLAKE3".to_owned() }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        td { "data-label": "Size", class: "num", "{format_bytes(a.size_bytes)}" }
                                                        td { "data-label": "Created", class: "mute", "{fmt_when(Some(&a.created_at))}" }
                                                        td { "data-label": "", class: "num",
                                                            div { class: "row-actions",
                                                                a { class: "btn ghost small", href: "{dl_href}", target: "_blank", rel: "noopener",
                                                                    Icon { name: "download".to_owned(), size: 14 }
                                                                }
                                                                if is_admin {
                                                                    {
                                                                        let c_yank = transport.clone();
                                                                        let cn_yank = cache.name.clone();
                                                                        let p_yank = a.path.clone();
                                                                        let next_yank = !a.yanked;
                                                                        rsx! {
                                                                            button {
                                                                                r#type: "button",
                                                                                class: "ghost small",
                                                                                onclick: move |_| {
                                                                                    let client = c_yank.clone();
                                                                                    let cname = cn_yank.clone();
                                                                                    let req = PatchArtifactReq {
                                                                                        path: p_yank.clone(),
                                                                                        yanked: Some(next_yank),
                                                                                        ..PatchArtifactReq::default()
                                                                                    };
                                                                                    spawn(async move {
                                                                                        let mut st = store.read().clone();
                                                                                        match st.patch_artifact(&client, cname, req).await {
                                                                                            Ok(_) => on_flash.call(Flash::success(if next_yank { "artifact yanked" } else { "artifact unyanked" })),
                                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                        }
                                                                                        store.set(st);
                                                                                    });
                                                                                },
                                                                                if a.yanked { "Unyank" } else { "Yank" }
                                                                            }
                                                                        }
                                                                    }
                                                                    ConfirmButton {
                                                                        label: "Delete".to_owned(),
                                                                        on_confirm: move |_| {
                                                                            let client = c_del.clone();
                                                                            let cname = cn.clone();
                                                                            let path = apath.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.delete_artifact(&client, cname, path).await {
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
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn CacheReleasesTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut loaded_cache = use_signal(String::new);
    let mut selected_repo = use_signal(String::new);
    let mut new_channel = use_signal(|| "latest".to_owned());
    let mut new_target = use_signal(String::new);

    let cname = cache.name.clone();
    let t_eff = transport.clone();
    use_effect(move || {
        if loaded_cache() != cname {
            loaded_cache.set(cname.clone());
            let client = t_eff.clone();
            let cn = cname.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_cache_releases(&client, cn).await;
                store.write().cache_releases = st.cache_releases;
            });
        }
    });

    let current = store.read().clone();

    rsx! {
        match &current.cache_releases {
            LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(repos) => {
                if repos.is_empty() {
                    rsx! {
                        EmptyState {
                            icon: "tag".to_owned(),
                            title: "No releases published in this cache".to_owned(),
                            hint: format!("Publish with `bank release push home:{} owner/repo v1.0.0 ./artifact --latest`", cache.name),
                        }
                    }
                } else {
                    let active_repo = if !selected_repo().is_empty()
                        && repos.iter().any(|r| r.repo == selected_repo())
                    {
                        selected_repo()
                    } else {
                        repos[0].repo.clone()
                    };
                    let view = repos
                        .iter()
                        .find(|r| r.repo == active_repo)
                        .cloned()
                        .unwrap_or_else(|| repos[0].clone());
                    let all_tags: Vec<String> = if !view.versions.is_empty() {
                        view.versions.iter().map(|v| v.version.clone()).collect()
                    } else {
                        view.releases.keys().rev().cloned().collect()
                    };

                    rsx! {
                        if repos.len() > 1 {
                            div { class: "filter-pills",
                                for r in repos {
                                    {
                                        let rn = r.repo.clone();
                                        let on = rn == view.repo;
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: if on { "fpill on" } else { "fpill" },
                                                onclick: move |_| selected_repo.set(rn.clone()),
                                                "{r.repo}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        section { class: "set",
                            h3 {
                                Icon { name: "branch".to_owned(), size: 15 }
                                "Mutable Channel Refs · {view.repo}"
                                span { class: "note", "{view.refs.len()} channel(s)" }
                            }
                            div {
                                if view.refs.is_empty() {
                                    p { class: "mute", "No channel refs configured yet (e.g. latest, stable)." }
                                } else {
                                    div { class: "channel-grid",
                                        for ch in &view.refs {
                                            {
                                                let ch_name = ch.channel.clone();
                                                let ch_repo = view.repo.clone();
                                                let ch_cache = cache.name.clone();
                                                let c_del_ref = transport.clone();
                                                rsx! {
                                                    div { class: "channel-card",
                                                        div { class: "channel-top",
                                                            Badge { label: ch.channel.clone(), tone: StatusTone::Ok }
                                                            span { class: "mute", "→" }
                                                            b { "{ch.target}" }
                                                            if is_admin {
                                                                ConfirmButton {
                                                                    label: "Delete".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c_del_ref.clone();
                                                                        let cn = ch_cache.clone();
                                                                        let rp = ch_repo.clone();
                                                                        let channel = ch_name.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.delete_release_ref(&client, cn, rp, channel).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        span { class: "mute", style: "font-size: var(--site-font-tiny);",
                                                            "Updated {fmt_when(Some(&ch.updated_at))}"
                                                            if let Some(by) = &ch.updated_by { " by {by}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if is_admin {
                                    div { class: "channel-edit-row",
                                        input {
                                            placeholder: "channel (e.g. latest, stable)",
                                            value: "{new_channel}",
                                            oninput: move |e| new_channel.set(e.value()),
                                        }
                                        if all_tags.is_empty() {
                                            input {
                                                placeholder: "target tag (e.g. v1.0.0)",
                                                value: "{new_target}",
                                                oninput: move |e| new_target.set(e.value()),
                                            }
                                        } else {
                                            select {
                                                value: "{new_target}",
                                                onchange: move |e| new_target.set(e.value()),
                                                option { value: "", "Select target tag…" }
                                                for tg in &all_tags {
                                                    option { value: "{tg}", "{tg}" }
                                                }
                                            }
                                        }
                                        {
                                            let c = transport.clone();
                                            let cn = cache.name.clone();
                                            let repo_slug = view.repo.clone();
                                            let fallback_tag = all_tags.first().cloned().unwrap_or_default();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "small",
                                                    onclick: move |_| {
                                                        let tgt = if new_target().trim().is_empty() {
                                                            fallback_tag.clone()
                                                        } else {
                                                            new_target().trim().to_owned()
                                                        };
                                                        let req = PutReleaseRefReq {
                                                            repo: repo_slug.clone(),
                                                            channel: new_channel().trim().to_owned(),
                                                            target: tgt,
                                                        };
                                                        let client = c.clone();
                                                        let cname = cn.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.put_release_ref(&client, cname, req).await {
                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Update channel ref"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        for tag in &all_tags {
                            if let Some(assets) = view.releases.get(tag) {
                                {
                                    let sha256sums: String = assets
                                        .iter()
                                        .map(|a| format!("{}  {}\n", a.sha256, a.name))
                                        .collect();
                                    let blake3sums: String = assets
                                        .iter()
                                        .map(|a| format!("{}  {}\n", a.blake3, a.name))
                                        .collect();
                                    let channels_here: Vec<String> = view
                                        .refs
                                        .iter()
                                        .filter(|r| r.target == *tag)
                                        .map(|r| r.channel.clone())
                                        .collect();
                                    rsx! {
                                        section { class: "set",
                                            h3 {
                                                Icon { name: "tag".to_owned(), size: 15 }
                                                "{tag}"
                                                for ch in &channels_here {
                                                    Badge { label: ch.clone(), tone: StatusTone::Ok }
                                                }
                                                span { class: "note",
                                                    span { class: "inline-copy-group",
                                                        span { "sha256sums" }
                                                        CopyButton { text: sha256sums, title: "Copy sha256sums".to_owned() }
                                                        span { "blake3sums" }
                                                        CopyButton { text: blake3sums, title: "Copy blake3sums".to_owned() }
                                                    }
                                                }
                                            }
                                            div {
                                                table { class: "record-table",
                                                    thead {
                                                        tr {
                                                            th { "Asset" }
                                                            th { "Platform" }
                                                            th { "SHA-256" }
                                                            th { class: "num", "Size" }
                                                            th { "Published" }
                                                            th { "" }
                                                        }
                                                    }
                                                    tbody {
                                                        for a in assets {
                                                            {
                                                                let dl_href = format!(
                                                                    "/bff/v1/bank/caches/{}/files/{}",
                                                                    encode_segment(&cache.name),
                                                                    encode_path_for_url(&a.path)
                                                                );
                                                                rsx! {
                                                                    tr {
                                                                        td { "data-label": "Asset",
                                                                            a { href: "{dl_href}", target: "_blank", rel: "noopener", b { "{a.name}" } }
                                                                        }
                                                                        td { "data-label": "Platform",
                                                                            if let Some(pl) = &a.platform {
                                                                                span { class: "chip", "{pl}" }
                                                                            } else {
                                                                                span { class: "mute", "—" }
                                                                            }
                                                                        }
                                                                        td { "data-label": "SHA-256",
                                                                            span { class: "hash-pill", title: "{a.sha256}",
                                                                                code { "{short_digest(&a.sha256, 12)}" }
                                                                                CopyButton { text: a.sha256.clone(), title: "Copy SHA-256".to_owned() }
                                                                            }
                                                                        }
                                                                        td { "data-label": "Size", class: "num", "{format_bytes(a.size_bytes)}" }
                                                                        td { "data-label": "Published", class: "mute", "{fmt_when(Some(&a.created_at))}" }
                                                                        td { "data-label": "", class: "num",
                                                                            a { class: "btn ghost small", href: "{dl_href}", target: "_blank", rel: "noopener",
                                                                                Icon { name: "download".to_owned(), size: 14 }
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
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn CacheLfsTab(
    transport: BrowserTransport,
    mut store: Signal<BankStore>,
    cache: CacheSummary,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut loaded_cache = use_signal(String::new);
    let mut repo_filter = use_signal(String::new);

    let cname = cache.name.clone();
    let t_eff = transport.clone();
    use_effect(move || {
        if loaded_cache() != cname {
            loaded_cache.set(cname.clone());
            let client = t_eff.clone();
            let cn = cname.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_cache_lfs(&client, cn).await;
                store.write().cache_lfs = st.cache_lfs;
            });
        }
    });

    let current = store.read().clone();
    let rf = repo_filter();

    rsx! {
        match &current.cache_lfs {
            LoadState::Idle | LoadState::Loading => rsx! { SkeletonRows { count: 4 } },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(lfs) => {
                let example_repo = if !rf.is_empty() {
                    rf.clone()
                } else {
                    lfs.repos
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "owner/repo".to_owned())
                };
                let lfs_cfg = format!(
                    "git config lfs.url {PUBLIC_URL}/{}/lfs/{example_repo}",
                    cache.name
                );
                let filtered: Vec<_> = lfs
                    .objects
                    .iter()
                    .filter(|o| rf.is_empty() || o.repo == rf)
                    .collect();

                rsx! {
                    div { class: "cmd-card", style: "margin-bottom: 16px;",
                        div { class: "ch",
                            b { "Configure Git LFS" }
                            span { class: "mute", "{format_count(lfs.objects.len() as u64)} objects · {format_bytes(lfs.total_bytes)}" }
                        }
                        div { class: "cb",
                            div { class: "cmd",
                                CopyButton { text: lfs_cfg.clone(), title: "Copy git config lfs.url".to_owned() }
                                pre { "{lfs_cfg}" }
                            }
                        }
                    }
                    if !lfs.repos.is_empty() {
                        div { class: "filter-pills",
                            button {
                                r#type: "button",
                                class: if rf.is_empty() { "fpill on" } else { "fpill" },
                                onclick: move |_| repo_filter.set(String::new()),
                                "All repos ({lfs.repos.len()})"
                            }
                            for r in &lfs.repos {
                                {
                                    let rn = r.clone();
                                    let on = rf == *r;
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if on { "fpill on" } else { "fpill" },
                                            onclick: move |_| repo_filter.set(rn.clone()),
                                            "{r}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if filtered.is_empty() {
                        EmptyState {
                            icon: "drive".to_owned(),
                            title: "No Git LFS objects stored yet".to_owned(),
                            hint: format!("Point any repository's lfs.url at {PUBLIC_URL}/{}/lfs/<owner>/<repo>", cache.name),
                        }
                    } else {
                        section { class: "set",
                            h3 {
                                "Git LFS Objects"
                                span { class: "note", "{filtered.len()} object(s)" }
                            }
                            div {
                                table { class: "record-table",
                                    thead {
                                        tr {
                                            th { "Repository" }
                                            th { "OID (SHA-256)" }
                                            th { class: "num", "Size" }
                                            th { "Uploaded by" }
                                            th { "Created" }
                                            th { "" }
                                        }
                                    }
                                    tbody {
                                        for obj in filtered {
                                            {
                                                let dl_href = format!(
                                                    "/bff/v1/bank/caches/{}/lfs/download?repo={}&oid={}",
                                                    encode_segment(&cache.name),
                                                    encode_segment(&obj.repo),
                                                    encode_segment(&obj.oid)
                                                );
                                                rsx! {
                                                    tr {
                                                        td { "data-label": "Repository", span { class: "chip", "{obj.repo}" } }
                                                        td { "data-label": "OID",
                                                            span { class: "hash-pill", title: "{obj.oid}",
                                                                code { "{short_digest(&obj.oid, 20)}" }
                                                                CopyButton { text: obj.oid.clone(), title: "Copy OID".to_owned() }
                                                            }
                                                        }
                                                        td { "data-label": "Size", class: "num", "{format_bytes(obj.size_bytes)}" }
                                                        td { "data-label": "Uploaded by", class: "mute", "{obj.created_by.as_deref().unwrap_or(\"—\")}" }
                                                        td { "data-label": "Created", class: "mute", "{fmt_when(Some(&obj.created_at))}" }
                                                        td { "data-label": "", class: "num",
                                                            {
                                                                let c_del = transport.clone();
                                                                let cn_del = cache.name.clone();
                                                                let r_del = obj.repo.clone();
                                                                let o_del = obj.oid.clone();
                                                                rsx! {
                                                                    div { class: "row-actions",
                                                                        a { class: "btn ghost small", href: "{dl_href}", target: "_blank", rel: "noopener",
                                                                            Icon { name: "download".to_owned(), size: 14 }
                                                                        }
                                                                        if is_admin {
                                                                            ConfirmButton {
                                                                                label: "Delete".to_owned(),
                                                                                on_confirm: move |_| {
                                                                                    let client = c_del.clone();
                                                                                    let cn = cn_del.clone();
                                                                                    let repo = r_del.clone();
                                                                                    let oid = o_del.clone();
                                                                                    spawn(async move {
                                                                                        let mut st = store.read().clone();
                                                                                        match st.delete_lfs_object(&client, cn, repo, oid).await {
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
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

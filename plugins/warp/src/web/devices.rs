//! Devices inventory page (8 columns, 5 status filter pills, tokens) and Device Detail workspace.

use super::{IssuedBanner, PathBadge, WarpRoute, device_pill_info, split_csv};
use crate::protocol::{
    MintEnrollTokenReq, MintedWarpToken, PostureRecheckReq, StopServeReq, StopTunnelReq,
    WarpSnapshot, fmt_when, short_id,
};
use crate::state::WarpStore;
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn DevicesView(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    minted: Option<MintedWarpToken>,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let default_net = snap
        .networks
        .first()
        .map(|n| n.id.clone())
        .unwrap_or_default();
    let mut tok_net = use_signal(move || default_net.clone());
    let mut tok_ttl = use_signal(|| "60".to_owned());
    let mut tok_tags = use_signal(String::new);

    let current = store.read().clone();
    let active_filter = if current.device_filter.is_empty() {
        "all".to_owned()
    } else {
        current.device_filter.clone()
    };

    let cnt_all = snap.devices.len();
    let cnt_online = snap
        .devices
        .iter()
        .filter(|d| d.agent_connected && d.membership_status.as_deref() != Some("suspended"))
        .count();
    let cnt_pending = snap
        .devices
        .iter()
        .filter(|d| d.membership_status.as_deref() == Some("pending"))
        .count();
    let cnt_suspended = snap
        .devices
        .iter()
        .filter(|d| d.membership_status.as_deref() == Some("suspended"))
        .count();
    let cnt_offline = snap
        .devices
        .iter()
        .filter(|d| {
            !d.agent_connected
                && d.membership_status.as_deref() != Some("pending")
                && d.membership_status.as_deref() != Some("suspended")
        })
        .count();

    let filtered: Vec<_> = current.filtered_devices().into_iter().cloned().collect();

    rsx! {
        PageBand {
            title: "Devices".to_owned(),
            icon: "server".to_owned(),
            summary: Some(rsx! {
                span { "{cnt_online} online · {cnt_all} total · {snap.stats.enrollment_tokens_active} active tokens" }
            }),
        }

        if let Some(m) = minted {
            IssuedBanner {
                minted: m,
                on_dismiss: move |_| store.write().last_minted = None,
            }
        }

        div { class: "toolbar",
            div { class: "joined",
                input {
                    placeholder: "Filter hostname, IP, endpoint ID, tag…",
                    value: "{current.search_query}",
                    oninput: move |e| store.write().search_query = e.value(),
                }
                select {
                    value: "{current.device_network}",
                    onchange: move |e| store.write().device_network = e.value(),
                    option { value: "", "All networks" }
                    for n in &snap.networks {
                        option { value: "{n.id}", "{n.name}" }
                    }
                }
                button { r#type: "button", class: "ghost", aria_label: "Search",
                    Icon { name: "search".to_owned(), size: 15 }
                }
            }

            details { class: "reveal",
                summary {
                    Icon { name: "key".to_owned(), size: 15 }
                    "Mint enrollment token"
                }
                div { class: "panel",
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            let fb_net = snap.networks.first().map(|n| n.id.clone()).unwrap_or_default();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let nid = if tok_net().is_empty() { fb_net.clone() } else { tok_net() };
                                let mins: u64 = tok_ttl().parse().unwrap_or(60).max(5);
                                let req = MintEnrollTokenReq {
                                    organization_id: String::new(),
                                    network_id: nid,
                                    tags: split_csv(&tok_tags()),
                                    ttl_seconds: mins * 60,
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.mint_enroll_token(&client, req).await {
                                        Ok(_) => {
                                            tok_tags.set(String::new());
                                            on_flash.call(Flash::success("Enrollment token minted"));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        div { class: "fields",
                            label { "network" }
                            select {
                                value: "{tok_net}",
                                onchange: move |e| tok_net.set(e.value()),
                                for n in &snap.networks {
                                    option { value: "{n.id}", "{n.name} ({n.cidr})" }
                                }
                            }
                            label { "TTL (minutes)" }
                            input { r#type: "number", min: "5", max: "10080", value: "{tok_ttl}", oninput: move |e| tok_ttl.set(e.value()) }
                            label { "tags" }
                            input { placeholder: "server,builder", value: "{tok_tags}", oninput: move |e| tok_tags.set(e.value()) }
                        }
                        div { class: "actions", button { r#type: "submit", "Mint token" } }
                    }
                }
            }
        }

        div { class: "filter-pills",
            for (key, cnt) in [
                ("all", cnt_all),
                ("online", cnt_online),
                ("pending", cnt_pending),
                ("offline", cnt_offline),
                ("suspended", cnt_suspended),
            ] {
                {
                    let k = key.to_owned();
                    let is_on = active_filter == key;
                    rsx! {
                        button {
                            r#type: "button",
                            class: if is_on { "fpill on" } else { "fpill" },
                            onclick: move |_| store.write().device_filter = k.clone(),
                            "{key} " b { "{cnt}" }
                        }
                    }
                }
            }
        }

        section { class: "set",
            h3 { "Enrolled Devices ({filtered.len()})" }
            div {
                if filtered.is_empty() {
                    div { class: "empty", "No devices match this filter." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "device" }
                                th { "network" }
                                th { "addresses" }
                                th { "status" }
                                th { "path" }
                                th { "posture" }
                                th { "tags" }
                                th { "" }
                            }
                        }
                        tbody {
                            for d in &filtered {
                                {
                                    let (st_label, st_tone) = device_pill_info(d);
                                    let net = d.network_id.as_deref().and_then(|nid| snap.networks.iter().find(|n| n.id == nid));
                                    let eval = snap.posture_evaluations.iter().find(|e| e.endpoint_id == d.endpoint_id);
                                    let dname = if d.name.is_empty() { short_id(&d.endpoint_id, 12) } else { d.name.clone() };
                                    let ep_link = d.endpoint_id.clone();
                                    let ep_insp = d.endpoint_id.clone();
                                    let ep_act = d.endpoint_id.clone();
                                    let ep_recheck = d.endpoint_id.clone();
                                    let ep_del = d.endpoint_id.clone();
                                    let is_active = d.membership_status.as_deref() == Some("active");
                                    let c1 = transport.clone();
                                    let c2 = transport.clone();
                                    let c3 = transport.clone();
                                    let net_link_id = net.map(|n| n.id.clone());
                                    let net_link_name = net.map(|n| n.name.clone());
                                    rsx! {
                                        tr {
                                            td {
                                                a {
                                                    class: "peer-link",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        on_navigate.call(WarpRoute::DeviceDetail { id: ep_link.clone() });
                                                    },
                                                    "{dname}"
                                                }
                                                if d.exit_node {
                                                    " "
                                                    Badge { label: "exit", tone: StatusTone::Ok }
                                                }
                                                span { class: "sub", code { "{short_id(&d.endpoint_id, 16)}" } }
                                            }
                                            td {
                                                if let (Some(nid), Some(nname)) = (net_link_id, net_link_name) {
                                                    a {
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            on_navigate.call(WarpRoute::ManagedMesh {
                                                                id: nid.clone(),
                                                                tab: "devices".to_owned(),
                                                            });
                                                        },
                                                        code { "{nname}" }
                                                    }
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            td {
                                                code { "{d.assigned_ip.as_deref().unwrap_or(\"—\")}" }
                                                span { class: "sub", code { "{d.tenant_ipv6}" } }
                                            }
                                            td { Badge { label: st_label, tone: st_tone } }
                                            td { PathBadge { path: d.path.clone(), latency_ms: d.latency_ms } }
                                            td {
                                                if let Some(ev) = eval {
                                                    Badge {
                                                        label: format!("{}%", ev.score),
                                                        tone: if ev.compliant { StatusTone::Ok } else { StatusTone::Warn }
                                                    }
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            td {
                                                span { class: "tag-list",
                                                    if d.tags.is_empty() {
                                                        span { class: "mute", "—" }
                                                    } else {
                                                        for tg in &d.tags {
                                                            Badge { label: tg.clone(), tone: StatusTone::None }
                                                        }
                                                    }
                                                }
                                            }
                                            td { class: "num",
                                                details { class: "menu",
                                                    summary { "Manage" }
                                                    div {
                                                        button {
                                                            r#type: "button",
                                                            class: "ghost small",
                                                            onclick: move |_| on_navigate.call(WarpRoute::DeviceDetail { id: ep_insp.clone() }),
                                                            "Inspect device"
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "small",
                                                            onclick: move |_| {
                                                                let client = c1.clone();
                                                                let ep = ep_act.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    let res = if is_active {
                                                                        st.suspend_device(&client, &ep).await
                                                                    } else {
                                                                        st.approve_device(&client, &ep).await
                                                                    };
                                                                    match res {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            },
                                                            if is_active { "Suspend" } else { "Approve" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "ghost small",
                                                            onclick: move |_| {
                                                                let client = c2.clone();
                                                                let req = PostureRecheckReq { endpoint_id: ep_recheck.clone() };
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.recheck_posture(&client, req).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            },
                                                            "Recheck posture"
                                                        }
                                                        ConfirmButton {
                                                            label: "Delete".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c3.clone();
                                                                let ep = ep_del.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.delete_device(&client, &ep).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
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

        section { class: "set",
            h3 { "Enrollment Tokens ({snap.enrollment_tokens.len()})" }
            div {
                if snap.enrollment_tokens.is_empty() {
                    div { class: "empty", "No enrollment tokens issued." }
                } else {
                    table {
                        thead { tr { th { "hash" } th { "network" } th { "tags" } th { "expires" } th { "state" } th { "" } } }
                        tbody {
                            for t in &snap.enrollment_tokens {
                                {
                                    let net_name = snap
                                        .networks
                                        .iter()
                                        .find(|n| n.id == t.network_id)
                                        .map(|n| n.name.clone())
                                        .unwrap_or_else(|| short_id(&t.network_id, 12));
                                    let thash = t.token_hash.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        tr {
                                            td { code { "{short_id(&t.token_hash, 16)}" } }
                                            td { code { "{net_name}" } }
                                            td {
                                                span { class: "tag-list",
                                                    if t.tags.is_empty() {
                                                        span { class: "mute", "—" }
                                                    } else {
                                                        for tg in &t.tags {
                                                            Badge { label: tg.clone(), tone: StatusTone::None }
                                                        }
                                                    }
                                                }
                                            }
                                            td { class: "mute", "{fmt_when(Some(&t.expires_at))}" }
                                            td { Badge { label: if t.used_at.is_some() { "used" } else { "active" }, tone: if t.used_at.is_some() { StatusTone::None } else { StatusTone::Ok } } }
                                            td { class: "num",
                                                ConfirmButton {
                                                    label: "Revoke".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = c.clone();
                                                        let h = thash.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.revoke_enroll_token(&client, &h).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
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

#[component]
pub fn DeviceDetailView(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    endpoint_id: String,
    minted: Option<MintedWarpToken>,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let Some(device) = snap
        .devices
        .iter()
        .find(|d| d.endpoint_id == endpoint_id)
        .cloned()
    else {
        return rsx! {
            PageBand {
                title: "not found".to_owned(),
                icon: "server".to_owned(),
                crumbs: vec![
                    ("meshes".to_owned(), "Meshes".to_owned()),
                    ("devices".to_owned(), "Devices".to_owned()),
                ],
                on_crumb: Some(EventHandler::new(move |tgt: String| {
                    if tgt == "devices" {
                        on_navigate.call(WarpRoute::JumpTab { tab: "devices".to_owned(), sub: String::new() });
                    } else {
                        on_navigate.call(WarpRoute::Root);
                    }
                })),
            }
            div { class: "card", p { "Device not found." } }
        };
    };

    let mut new_tag = use_signal(String::new);
    let mut lbl_key = use_signal(String::new);
    let mut lbl_val = use_signal(String::new);
    let init_consent = device
        .send_consent
        .clone()
        .unwrap_or_else(|| "prompt".to_owned());
    let mut consent_mode = use_signal(move || init_consent.clone());

    let net = device
        .network_id
        .as_deref()
        .and_then(|nid| snap.networks.iter().find(|n| n.id == nid))
        .cloned();
    let tunnels: Vec<_> = snap
        .tunnels
        .iter()
        .filter(|t| t.endpoint_id == device.endpoint_id)
        .cloned()
        .collect();
    let serves: Vec<_> = snap
        .serves
        .iter()
        .filter(|s| s.endpoint_id == device.endpoint_id)
        .cloned()
        .collect();
    let sub_routes: Vec<_> = snap
        .subnet_routes
        .iter()
        .filter(|r| r.endpoint_id == device.endpoint_id)
        .cloned()
        .collect();
    let host_routes: Vec<_> = snap
        .hostname_routes
        .iter()
        .filter(|r| r.endpoint_id == device.endpoint_id)
        .cloned()
        .collect();
    let posture = snap
        .posture_evaluations
        .iter()
        .find(|p| p.endpoint_id == device.endpoint_id)
        .cloned();
    let name = if device.name.is_empty() {
        short_id(&device.endpoint_id, 12)
    } else {
        device.name.clone()
    };
    let (st_label, st_tone) = device_pill_info(&device);
    let is_active = device.membership_status.as_deref() == Some("active");
    let cli_snippet = format!(
        "warp ping {name}\nwarp ssh {name}\nwarp tunnel 8080 --subdomain {name}\nwarp share 3000 --allow tag:admin\nwarp send ./file.tar.zst {name}"
    );

    let ep_status = device.endpoint_id.clone();
    let ep_exit = device.endpoint_id.clone();
    let ep_recheck = device.endpoint_id.clone();
    let ep_del = device.endpoint_id.clone();
    let next_exit = !device.exit_node;

    rsx! {
        PageBand {
            title: name.clone(),
            icon: "server".to_owned(),
            crumbs: vec![
                ("meshes".to_owned(), "Meshes".to_owned()),
                ("devices".to_owned(), "Devices".to_owned()),
            ],
            summary: Some(rsx! {
                Badge { label: st_label, tone: st_tone }
                PathBadge { path: device.path.clone(), latency_ms: device.latency_ms }
                div { class: "inline-actions",
                    button {
                        r#type: "button",
                        class: if is_active { "ghost small" } else { "small" },
                        onclick: {
                            let c = transport.clone();
                            move |_| {
                                let client = c.clone();
                                let ep = ep_status.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    let res = if is_active {
                                        st.suspend_device(&client, &ep).await
                                    } else {
                                        st.approve_device(&client, &ep).await
                                    };
                                    match res {
                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        if is_active { "Suspend" } else { "Approve" }
                    }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: {
                            let c = transport.clone();
                            move |_| {
                                let client = c.clone();
                                let ep = ep_exit.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.set_exit_node(&client, &ep, next_exit).await {
                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        if device.exit_node { "Disable exit node" } else { "Enable exit node" }
                    }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: {
                            let c = transport.clone();
                            move |_| {
                                let client = c.clone();
                                let req = PostureRecheckReq { endpoint_id: ep_recheck.clone() };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.recheck_posture(&client, req).await {
                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        "Recheck posture"
                    }
                    ConfirmButton {
                        label: "Delete".to_owned(),
                        on_confirm: {
                            let c = transport.clone();
                            move |_| {
                                let client = c.clone();
                                let ep = ep_del.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.delete_device(&client, &ep).await {
                                        Ok(r) => {
                                            on_flash.call(Flash::success(r.message));
                                            on_navigate.call(WarpRoute::JumpTab {
                                                tab: "devices".to_owned(),
                                                sub: String::new(),
                                            });
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        }
                    }
                }
            }),
            on_crumb: Some(EventHandler::new(move |tgt: String| {
                if tgt == "devices" {
                    on_navigate.call(WarpRoute::JumpTab {
                        tab: "devices".to_owned(),
                        sub: String::new(),
                    });
                } else {
                    on_navigate.call(WarpRoute::Root);
                }
            })),
        }

        if let Some(m) = minted {
            IssuedBanner {
                minted: m,
                on_dismiss: move |_| store.write().last_minted = None,
            }
        }

        div { class: "cols",
            div {
                section { class: "set",
                    h3 { "Tags" }
                    div {
                        div { class: "tag-list", style: "margin-bottom: var(--s3);",
                            if device.tags.is_empty() {
                                span { class: "mute", "No tags assigned." }
                            } else {
                                for t in &device.tags {
                                    {
                                        let tg = t.clone();
                                        let ep = device.endpoint_id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            span { class: "tag-chip",
                                                code { "tag:{t}" }
                                                button {
                                                    r#type: "button",
                                                    title: "Remove",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let id = ep.clone();
                                                        let tag_name = tg.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.remove_device_tag(&client, &id, &tag_name).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "×"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        form {
                            class: "inline",
                            onsubmit: {
                                let c = transport.clone();
                                let ep = device.endpoint_id.clone();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let id = ep.clone();
                                    let tg = new_tag();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_device_tag(&client, &id, tg).await {
                                            Ok(r) => {
                                                new_tag.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            input {
                                required: true,
                                placeholder: "add tag (e.g. prod)",
                                value: "{new_tag}",
                                oninput: move |e| new_tag.set(e.value()),
                            }
                            button { r#type: "submit", class: "small", "Add tag" }
                        }
                    }
                }

                section { class: "set",
                    h3 { "Labels ({device.labels.len()})" }
                    div {
                        if !device.labels.is_empty() {
                            table {
                                thead { tr { th { "key" } th { "value" } th { "" } } }
                                tbody {
                                    for (k, v) in &device.labels {
                                        {
                                            let key = k.clone();
                                            let ep = device.endpoint_id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { code { "{k}" } }
                                                    td { code { "{v}" } }
                                                    td { class: "num",
                                                        ConfirmButton {
                                                            label: "Delete".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let id = ep.clone();
                                                                let lk = key.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.delete_device_label(&client, &id, &lk).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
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
                        form {
                            class: "inline",
                            style: "margin-top: var(--s3);",
                            onsubmit: {
                                let c = transport.clone();
                                let ep = device.endpoint_id.clone();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let id = ep.clone();
                                    let k = lbl_key();
                                    let v = lbl_val();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.set_device_label(&client, &id, k, v).await {
                                            Ok(r) => {
                                                lbl_key.set(String::new());
                                                lbl_val.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            input { required: true, placeholder: "key", value: "{lbl_key}", oninput: move |e| lbl_key.set(e.value()) }
                            input { required: true, placeholder: "value", value: "{lbl_val}", oninput: move |e| lbl_val.set(e.value()) }
                            button { r#type: "submit", class: "small", "Set label" }
                        }
                    }
                }

                if !sub_routes.is_empty() || !host_routes.is_empty() {
                    section { class: "set",
                        h3 { "Routes on {name} ({sub_routes.len() + host_routes.len()})" }
                        div {
                            table {
                                thead { tr { th { "kind" } th { "match" } th { "target" } } }
                                tbody {
                                    for r in &sub_routes {
                                        tr {
                                            td { Badge { label: "subnet", tone: StatusTone::None } }
                                            td { code { "{r.cidr}" } }
                                            td { if r.description.is_empty() { "—" } else { "{r.description}" } }
                                        }
                                    }
                                    for r in &host_routes {
                                        tr {
                                            td { Badge { label: "dns", tone: StatusTone::None } }
                                            td { code { "{r.hostname}" } }
                                            td { code { "{r.target_ip}" } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                section { class: "set",
                    h3 { "Public Tunnels ({tunnels.len()})" }
                    div {
                        if tunnels.is_empty() {
                            div { class: "empty", "No public tunnels on this device." }
                        } else {
                            table {
                                thead { tr { th { "hostname" } th { "port" } th { "protocol" } th { "status" } th { "" } } }
                                tbody {
                                    for t in &tunnels {
                                        {
                                            let tid = t.id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { a { class: "peer-link", href: "https://{t.public_hostname}", target: "_blank", rel: "noreferrer", "{t.public_hostname}" } }
                                                    td { code { ":{t.local_port}" } }
                                                    td { Badge { label: t.protocol.clone(), tone: StatusTone::None } }
                                                    td { Badge { label: t.status.clone(), tone: if t.status == "active" { StatusTone::Ok } else { StatusTone::Warn } } }
                                                    td { class: "num",
                                                        ConfirmButton {
                                                            label: "Stop".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let req = StopTunnelReq { tunnel_id: tid.clone() };
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.stop_tunnel(&client, req).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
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

                section { class: "set",
                    h3 { "Private Serves ({serves.len()})" }
                    div {
                        if serves.is_empty() {
                            div { class: "empty", "No private serves on this device." }
                        } else {
                            table {
                                thead { tr { th { "internal host" } th { "port" } th { "protocol" } th { "access" } th { "" } } }
                                tbody {
                                    for s in &serves {
                                        {
                                            let sid = s.id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { code { "{s.internal_hostname}" } }
                                                    td { code { ":{s.local_port}" } }
                                                    td { Badge { label: s.protocol.clone(), tone: StatusTone::None } }
                                                    td {
                                                        span { class: "tag-list",
                                                            Badge { label: s.access_mode.clone(), tone: StatusTone::None }
                                                            for tg in &s.allowed_tags {
                                                                Badge { label: tg.clone(), tone: StatusTone::None }
                                                            }
                                                        }
                                                    }
                                                    td { class: "num",
                                                        ConfirmButton {
                                                            label: "Stop".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let req = StopServeReq { serve_id: sid.clone() };
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.stop_serve(&client, req).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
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

                div { class: "cmd-card",
                    div { class: "ch", b { "Warp CLI" } span { class: "mute", "{name}" } }
                    div { class: "cb",
                        div { class: "cmd",
                            CopyButton { text: cli_snippet.clone(), title: "Copy CLI commands".to_owned() }
                            pre { "{cli_snippet}" }
                        }
                    }
                }
            }

            div { class: "side",
                div { class: "box",
                    div { class: "bh",
                        Icon { name: "server".to_owned(), size: 15 }
                        b { "Identity & Routing" }
                    }
                    div { class: "bb",
                        dl { class: "kv",
                            dt { "Network" }
                            dd {
                                if let Some(n) = net {
                                    {
                                        let nid = n.id.clone();
                                        rsx! {
                                            a {
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    on_navigate.call(WarpRoute::ManagedMesh {
                                                        id: nid.clone(),
                                                        tab: "devices".to_owned(),
                                                    });
                                                },
                                                "{n.name}"
                                            }
                                        }
                                    }
                                } else {
                                    "—"
                                }
                            }
                            dt { "IPv4" } dd { code { "{device.assigned_ip.as_deref().unwrap_or(\"—\")}" } }
                            dt { "IPv6" } dd { code { "{device.tenant_ipv6}" } }
                            dt { "Public IP" } dd { code { "{device.public_ip.as_deref().unwrap_or(\"—\")}" } }
                            dt { "OS" } dd { "{device.os.as_deref().unwrap_or(\"—\")}" }
                            dt { "Exit Node" } dd { Badge { label: if device.exit_node { "enabled" } else { "disabled" }, tone: if device.exit_node { StatusTone::Ok } else { StatusTone::None } } }
                            dt { "Inactivity TTL" } dd { "{device.inactivity_ttl.as_deref().unwrap_or(\"never\")}" }
                            dt { "Last seen" } dd { "{fmt_when(Some(&device.last_seen))}" }
                        }
                        form {
                            class: "inline",
                            style: "margin-top: var(--s3);",
                            onsubmit: {
                                let c = transport.clone();
                                let ep = device.endpoint_id.clone();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let id = ep.clone();
                                    let mode = consent_mode();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.set_send_consent(&client, &id, mode).await {
                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            select {
                                value: "{consent_mode}",
                                onchange: move |e| consent_mode.set(e.value()),
                                option { value: "auto_accept", "send: auto_accept" }
                                option { value: "prompt", "send: prompt" }
                                option { value: "deny", "send: deny" }
                            }
                            button { r#type: "submit", class: "ghost small", "Save" }
                        }
                    }
                }

                div { class: "box",
                    div { class: "bh",
                        Icon { name: "check".to_owned(), size: 15 }
                        b { "Posture Compliance" }
                    }
                    div { class: "bb",
                        if let Some(ev) = posture {
                            dl { class: "kv",
                                dt { "Status" }
                                dd {
                                    Badge {
                                        label: if ev.compliant { format!("compliant · {}%", ev.score) } else { format!("non-compliant · {}%", ev.score) },
                                        tone: if ev.compliant { StatusTone::Ok } else { StatusTone::Warn }
                                    }
                                }
                                dt { "Passed" }
                                dd {
                                    span { class: "tag-list",
                                        if ev.passed.is_empty() {
                                            "—"
                                        } else {
                                            for c in &ev.passed {
                                                Badge { label: c.clone(), tone: StatusTone::Ok }
                                            }
                                        }
                                    }
                                }
                                dt { "Failed" }
                                dd {
                                    span { class: "tag-list",
                                        if ev.failed.is_empty() {
                                            span { class: "mute", "none" }
                                        } else {
                                            for c in &ev.failed {
                                                Badge { label: c.clone(), tone: StatusTone::Fail }
                                            }
                                        }
                                    }
                                }
                                dt { "Evaluated" } dd { "{fmt_when(Some(&ev.evaluated_at))}" }
                            }
                        } else {
                            p { class: "mute", "No posture evaluation recorded yet." }
                        }
                    }
                }
            }
        }
    }
}

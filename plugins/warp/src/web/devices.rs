//! Devices inventory page (8 columns, 5 status filter pills, tokens) and Device Detail workspace.

use super::{
    AgentConfigGenerator, IssuedBanner, PathBadge, QuickEnrollWizard, WarpRoute, device_pill_info,
};
use crate::protocol::{
    MintedWarpToken, PostureRecheckReq, StopServeReq, StopTunnelReq, WarpSnapshot, fmt_when,
    short_id,
};
use crate::state::WarpStore;
use dioxus::prelude::*;
use halo_core::format::format_bytes;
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
    #[props(default = false)] open_wizard: bool,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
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
                super::RefreshControls {}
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
            halo_plugin::kit::FilterField {
                    placeholder: "Filter hostname, IP, endpoint ID, tag…",
                    value: "{current.search_query}",
                    on_filter: move |value| store.write().search_query = value,
                }
            select {
                    aria_label: "Network",
                    value: "{current.device_network}",
                    onchange: move |e| store.write().device_network = e.value(),
                    option { value: "", "All networks" }
                    for n in &snap.networks {
                        option { value: "{n.id}", "{n.name}" }
                    }
                }

            details { class: "reveal", open: open_wizard,
                summary {
                    Icon { name: "key".to_owned(), size: 15 }
                    "Quick-Enroll Wizard"
                }
                div { class: "panel",
                    QuickEnrollWizard {
                        transport: transport.clone(),
                        store,
                        snap: snap.clone(),
                        on_flash,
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
                    halo_plugin::kit::EmptyState {
                        icon: "server",
                        title: if cnt_all == 0 { "No devices enrolled" } else { "No matching devices" },
                        hint: if cnt_all == 0 { "Use Quick-Enroll to connect a device." } else { "Check the network and status filters." },
                    }
                } else {
                    table { class: "record-table",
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
                                            td { "data-label": "Device",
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
                                            td { "data-label": "Network",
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
                                            td { "data-label": "Addresses",
                                                code { "{d.assigned_ip.as_deref().unwrap_or(\"—\")}" }
                                                span { class: "sub", code { "{d.tenant_ipv6}" } }
                                            }
                                            td { "data-label": "Status", Badge { label: st_label, tone: st_tone } }
                                            td { "data-label": "Path", PathBadge { path: d.path.clone(), latency_ms: d.latency_ms } }
                                            td { "data-label": "Posture",
                                                if let Some(ev) = eval {
                                                    Badge {
                                                        label: format!("{}%", ev.score),
                                                        tone: if ev.compliant { StatusTone::Ok } else { StatusTone::Warn }
                                                    }
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            td { "data-label": "Tags",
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
                                            td { "data-label": "", class: "num",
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
                    table { class: "record-table",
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
                                            td { "data-label": "Hash", code { "{short_id(&t.token_hash, 16)}" } }
                                            td { "data-label": "Network", code { "{net_name}" } }
                                            td { "data-label": "Tags",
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
                                            td { "data-label": "Expires", class: "mute", "{fmt_when(Some(&t.expires_at))}" }
                                            td { "data-label": "State", Badge { label: if t.used_at.is_some() { "used" } else { "active" }, tone: if t.used_at.is_some() { StatusTone::None } else { StatusTone::Ok } } }
                                            td { "data-label": "", class: "num",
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
    let mut expiry_choice = use_signal(|| "never".to_owned());

    let peer_links: Vec<_> = snap
        .peer_metrics
        .iter()
        .filter(|m| m.from_endpoint_id == device.endpoint_id)
        .cloned()
        .collect();
    let presence: Vec<_> = snap
        .presence_events
        .iter()
        .filter(|e| e.endpoint_id == device.endpoint_id)
        .take(25)
        .cloned()
        .collect();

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
                super::RefreshControls {}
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
                                            let tep = t.endpoint_id.clone();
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
                                                                let req = StopTunnelReq {
                                                                    tunnel_id: tid.clone(),
                                                                    endpoint_id: Some(tep.clone()),
                                                                };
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
                                            let sep = s.endpoint_id.clone();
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
                                                                let req = StopServeReq {
                                                                    serve_id: sid.clone(),
                                                                    endpoint_id: Some(sep.clone()),
                                                                };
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

                section { class: "set",
                    h3 { "Peer Mesh Links ({peer_links.len()})" }
                    div {
                        if peer_links.is_empty() {
                            div { class: "empty", "No peer telemetry recorded yet." }
                        } else {
                            table {
                                thead { tr { th { "peer" } th { "path" } th { "rtt" } th { "loss" } th { "tx / rx" } th { "updated" } } }
                                tbody {
                                    for pm in &peer_links {
                                        {
                                            let peer_dev = snap.devices.iter().find(|d| d.endpoint_id == pm.to_endpoint_id);
                                            let peer_name = peer_dev
                                                .map(|d| if d.name.is_empty() { short_id(&d.endpoint_id, 12) } else { d.name.clone() })
                                                .unwrap_or_else(|| short_id(&pm.to_endpoint_id, 12));
                                            let peer_ep = pm.to_endpoint_id.clone();
                                            let loss_pct = pm.packet_loss_bps.unwrap_or(0) as f64 / 100.0;
                                            let rtt_str = pm.latency_ms.map(|v| format!("{v:.1} ms")).unwrap_or_else(|| "—".to_owned());
                                            let is_direct = pm.direct.unwrap_or(false);
                                            rsx! {
                                                tr {
                                                    td {
                                                        a {
                                                            class: "peer-link",
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                on_navigate.call(WarpRoute::DeviceDetail { id: peer_ep.clone() });
                                                            },
                                                            "{peer_name}"
                                                        }
                                                    }
                                                    td {
                                                        Badge {
                                                            label: if is_direct { "direct" } else { "relayed" },
                                                            tone: if is_direct { StatusTone::Ok } else { StatusTone::Warn }
                                                        }
                                                    }
                                                    td { code { "{rtt_str}" } }
                                                    td { code { "{loss_pct:.2}%" } }
                                                    td { code { "{format_bytes(pm.bytes_tx)} / {format_bytes(pm.bytes_rx)}" } }
                                                    td { class: "mute", "{fmt_when(Some(&pm.updated_at))}" }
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
                    h3 { "Presence History ({presence.len()})" }
                    div {
                        if presence.is_empty() {
                            div { class: "empty", "No presence events recorded for this device." }
                        } else {
                            table {
                                thead { tr { th { "event" } th { "public ip" } th { "when" } } }
                                tbody {
                                    for ev in &presence {
                                        tr {
                                            td {
                                                Badge {
                                                    label: ev.event.clone(),
                                                    tone: if ev.event.contains("connect") && !ev.event.contains("dis") {
                                                        StatusTone::Ok
                                                    } else {
                                                        StatusTone::Warn
                                                    }
                                                }
                                            }
                                            td { code { "{ev.public_ip.as_deref().unwrap_or(\"—\")}" } }
                                            td { class: "mute", "{fmt_when(Some(&ev.at))}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(ref eff) = device.effective_config {
                    {
                        let pretty = serde_json::to_string_pretty(eff).unwrap_or_else(|_| eff.to_string());
                        rsx! {
                            section { class: "set",
                                h3 { "Effective Agent Config" }
                                div {
                                    div { class: "cmd",
                                        CopyButton { text: pretty.clone(), title: "Copy effective config".to_owned() }
                                        pre { "{pretty}" }
                                    }
                                }
                            }
                        }
                    }
                }

                {
                    let ctrl = if snap.ops.control_url.is_empty() {
                        "https://warp.bresilla.com".to_owned()
                    } else {
                        snap.ops.control_url.clone()
                    };
                    rsx! {
                        div { style: "margin-bottom: var(--s4);",
                            AgentConfigGenerator {
                                control_url: ctrl,
                                serves: serves.clone(),
                                dns_records: host_routes.clone(),
                                subtitle: name.clone(),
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
                            dt { "Exit Node" }
                            dd {
                                Badge { label: if device.exit_node { "enabled" } else { "disabled" }, tone: if device.exit_node { StatusTone::Ok } else { StatusTone::None } }
                                if !device.exit_allowed_cidrs.is_empty() {
                                    div { class: "tag-list", style: "margin-top: 4px;",
                                        for cidr in &device.exit_allowed_cidrs {
                                            Badge { label: cidr.clone(), tone: StatusTone::None }
                                        }
                                    }
                                }
                            }
                            dt { "Key Expiry" }
                            dd {
                                if let Some(exp) = &device.expired_at {
                                    Badge { label: format!("expires {}", fmt_when(Some(exp))), tone: StatusTone::Warn }
                                } else {
                                    span { "{device.inactivity_ttl.as_deref().unwrap_or(\"never\")}" }
                                }
                            }
                            dt { "Send Inbox" }
                            dd {
                                code { "{device.send_inbox_path.as_deref().unwrap_or(\"default\")}" }
                                if device.send_pin_blobs {
                                    " "
                                    Badge { label: "pin blobs", tone: StatusTone::Ok }
                                }
                            }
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
                                    let expires_in = expiry_choice();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.set_device_expiry(&client, &id, expires_in).await {
                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            select {
                                value: "{expiry_choice}",
                                onchange: move |e| expiry_choice.set(e.value()),
                                option { value: "never", "expiry: never" }
                                option { value: "7 days", "expiry: 7 days" }
                                option { value: "30 days", "expiry: 30 days" }
                                option { value: "90 days", "expiry: 90 days" }
                            }
                            button { r#type: "submit", class: "ghost small", "Set expiry" }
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

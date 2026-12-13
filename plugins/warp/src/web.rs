//! Dioxus web plugin for `warp` (mesh, live HMAC admin commands, tokens, posture & audit).

use crate::protocol::{
    KillSshReq, MintEnrollTokenReq, MintServiceTokenReq, PostureRecheckReq, StopServeReq,
    StopTunnelReq, TransferActionReq,
};
use crate::state::{LoadState, WarpStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, PageBand, SshKeysPanel, StatusDot},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};

#[derive(Debug, Clone, Copy, Default)]
pub struct WarpWebPlugin;

impl HaloWebPlugin for WarpWebPlugin {
    fn id(&self) -> &'static str {
        "warp"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn nav_tabs(&self) -> Vec<(String, String)> {
        crate::manifest()
            .nav
            .into_iter()
            .map(|n| (n.id, n.label))
            .collect()
    }

    fn account_tabs(&self, _is_admin: bool) -> Vec<(String, String)> {
        vec![
            ("audit".to_owned(), "Audit Log".to_owned()),
            ("sshkeys".to_owned(), "SSH Keys".to_owned()),
        ]
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        rsx! {
            WarpView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_flash,
            }
        }
    }
}

#[component]
pub fn WarpView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(WarpStore::default);
    let mut loaded = use_signal(|| false);
    let mut mesh_query = use_signal(String::new);
    let mut mesh_kind = use_signal(|| "all".to_owned());
    let mut expose_subtab = use_signal(|| "tunnels".to_owned());
    let mut inspected_net = use_signal(|| Option::<String>::None);
    let mut enroll_org = use_signal(String::new);
    let mut enroll_net = use_signal(String::new);
    let mut svc_kind = use_signal(|| "relay".to_owned());
    let mut svc_name = use_signal(String::new);

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&c).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();
    let (band_title, band_icon) = match active_tab.as_str() {
        "devices" => ("Devices", "server"),
        "tunnels" => ("Expose", "globe"),
        "edges" => ("Edges & Relays", "globe"),
        "posture" => ("Security & Posture", "shield"),
        "topology" => ("Topology", "overview"),
        "audit" => ("Audit Log", "history"),
        "sshkeys" => ("SSH Keys", "key"),
        _ => ("Meshes", "globe"),
    };

    let band_summary = current.snapshot.data().map(|snap| {
        let nets = snap.stats.networks;
        let url = if !snap.ops.control_url.is_empty() {
            snap.ops.control_url.clone()
        } else {
            format!("https://{}", snap.ops.edge_domain)
        };
        rsx! { span { "{nets} central · 0 P2P · {url}" } }
    });

    rsx! {
        PageBand {
            title: band_title.to_owned(),
            icon: band_icon.to_owned(),
            summary: band_summary,
        }

        if active_tab == "sshkeys" {
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else {
            match &current.snapshot {
                LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty", "Loading warp mesh snapshot…" } },
                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                LoadState::Ready(snap) => {
                    let dev_pct = (snap.stats.devices_online * 100)
                        .checked_div(snap.stats.devices_total)
                        .unwrap_or(0);
                    let active_serves = snap.serves.iter().filter(|s| s.status == "active").count();
                    let active_ssh = snap.ssh_sessions.iter().filter(|s| s.status == "active").count();
                    let pending_devs = snap
                        .devices
                        .iter()
                        .filter(|d| d.membership_status.as_deref() == Some("pending"))
                        .count();
                    let pending_xfers = snap
                        .transfers
                        .iter()
                        .filter(|t| t.status == "pending")
                        .count();
                    let pending_total = pending_devs + pending_xfers;
                    let posture_total = snap.posture_evaluations.len();
                    let posture_ok = snap.posture_evaluations.iter().filter(|e| e.compliant).count();
                    let posture_pct = (posture_ok * 100)
                        .checked_div(posture_total)
                        .unwrap_or(100);

                    rsx! {
                        if active_tab == "overview" {
                            if pending_total > 0 {
                                div { class: "alert-banner",
                                    span {
                                        StatusDot { tone: StatusTone::Warn }
                                        b { "{pending_total} pending approval(s)" }
                                        span { class: "mute", " ({pending_devs} managed device, {pending_xfers} pending file transfer)" }
                                    }
                                }
                            }

                            div { class: "kpis",
                                div { class: "kpi",
                                    span { class: "label", "Central Managed" }
                                    span { class: "val",
                                        "{snap.stats.networks}"
                                        Badge { label: "central", tone: StatusTone::None }
                                    }
                                    div { class: "meter ok", i { style: "width: {dev_pct}%;" } }
                                    span { class: "sub", "{snap.stats.devices_online}/{snap.stats.devices_total} devices online" }
                                }
                                div { class: "kpi",
                                    span { class: "label", "Direct P2P" }
                                    span { class: "val",
                                        "0"
                                        Badge { label: "p2p", tone: StatusTone::Ok }
                                    }
                                    div { class: "meter ok", i { style: "width: 0%;" } }
                                    span { class: "sub", "0 peers online" }
                                }
                                div { class: "kpi",
                                    span { class: "label", "Expose & Edges" }
                                    span { class: "val",
                                        "{snap.stats.tunnels_active}"
                                        span { class: "sub", "tunnels · {active_serves} serves" }
                                    }
                                    span { class: "sub", "{snap.stats.edges_healthy}/{snap.stats.edges_total} edges · {snap.domains.len()} domains · {active_ssh} SSH" }
                                }
                                div { class: "kpi",
                                    span { class: "label", "Security & Posture" }
                                    span { class: "val",
                                        "{posture_pct}%"
                                        span { class: "sub", "compliant" }
                                    }
                                    div {
                                        class: if posture_pct == 100 { "meter ok" } else { "meter warn" },
                                        i { style: "width: {posture_pct}%;" }
                                    }
                                    span { class: "sub", "{snap.stats.policies} ACL · {snap.posture_definitions.len()} checks · {snap.ops.posture_enforcement}" }
                                }
                            }

                            div { class: "toolbar",
                                div { class: "joined",
                                    input {
                                        placeholder: "Filter meshes by name or CIDR…",
                                        value: "{mesh_query}",
                                        oninput: move |e| mesh_query.set(e.value()),
                                    }
                                    button { r#type: "button", class: "ghost", aria_label: "Filter",
                                        Icon { name: "search".to_owned(), size: 15 }
                                    }
                                }
                                details { class: "reveal",
                                    summary {
                                        Icon { name: "plus".to_owned(), size: 15 }
                                        "Enroll device"
                                    }
                                    div { class: "panel",
                                        div { class: "fields",
                                            label { "org id" }
                                            input { placeholder: "org-id", value: "{enroll_org}", oninput: move |e| enroll_org.set(e.value()) }
                                            label { "network id" }
                                            input { placeholder: "network-id", value: "{enroll_net}", oninput: move |e| enroll_net.set(e.value()) }
                                            span {}
                                            {
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let req = MintEnrollTokenReq {
                                                                organization_id: enroll_org(),
                                                                network_id: enroll_net(),
                                                                tags: Vec::new(),
                                                                ttl_seconds: 3600,
                                                            };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.mint_enroll_token(&client, req).await {
                                                                    Ok(_) => on_flash.call(Flash::success("Enrollment token minted")),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Mint enroll token"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            if let Some(minted) = &current.last_minted {
                                div { class: "token-banner",
                                    div { class: "tb-head",
                                        b { StatusDot { tone: StatusTone::Ok } "{minted.kind}" }
                                    }
                                    div { class: "cmd",
                                        CopyButton { text: minted.token.clone(), title: "Copy token".to_owned() }
                                        pre { "{minted.token}" }
                                    }
                                }
                            }

                            div { class: "filter-pills",
                                {
                                    let mk = mesh_kind();
                                    let n_total = snap.networks.len();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if mk == "all" { "fpill on" } else { "fpill" },
                                            onclick: move |_| mesh_kind.set("all".to_owned()),
                                            "All meshes " b { "{n_total}" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: if mk == "central" { "fpill on" } else { "fpill" },
                                            onclick: move |_| mesh_kind.set("central".to_owned()),
                                            "Central managed " b { "{n_total}" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: if mk == "p2p" { "fpill on" } else { "fpill" },
                                            onclick: move |_| mesh_kind.set("p2p".to_owned()),
                                            "Direct P2P " b { "0" }
                                        }
                                    }
                                }
                            }

                            {
                                let mq = mesh_query().trim().to_lowercase();
                                let show_central = mesh_kind() != "p2p";
                                let filtered_nets: Vec<_> = if show_central {
                                    snap.networks
                                        .iter()
                                        .filter(|n| {
                                            mq.is_empty()
                                                || n.name.to_lowercase().contains(&mq)
                                                || n.cidr.to_lowercase().contains(&mq)
                                        })
                                        .collect()
                                } else {
                                    Vec::new()
                                };
                                rsx! {
                                    if filtered_nets.is_empty() {
                                        div { class: "card empty mute", "No meshes match this filter." }
                                    } else {
                                        div { class: "mesh-grid",
                                            for net in filtered_nets {
                                                {
                                                    let net_devs: Vec<_> = snap.devices.iter().filter(|d| d.network_id.as_deref() == Some(net.id.as_str())).collect();
                                                    let net_tunnels = snap.tunnels.iter().filter(|t| t.network_id == net.id && t.status == "active").count();
                                                    let net_serves = snap.serves.iter().filter(|s| s.network_id == net.id && s.status == "active").count();
                                                    let org_slug = snap
                                                        .organizations
                                                        .iter()
                                                        .find(|o| o.id == net.organization_id)
                                                        .map(|o| o.slug.as_str())
                                                        .unwrap_or("org");
                                                    let online = net_devs.iter().filter(|d| d.agent_connected).count();
                                                    let total = net_devs.len();
                                                    let pct = (online * 100).checked_div(total).unwrap_or(0);
                                                    let nid_inspect = net.id.clone();
                                                    let nid_enroll = net.id.clone();
                                                    let oid_enroll = net.organization_id.clone();
                                                    let c_enroll = transport.clone();
                                                    rsx! {
                                                        div { class: "mesh-card",
                                                            div { class: "head",
                                                                span { class: "name", "{net.name}" }
                                                                div { class: "badges",
                                                                    Badge { label: "central", tone: StatusTone::None }
                                                                    Badge {
                                                                        label: if net.default_action.is_empty() { "allow".to_owned() } else { net.default_action.clone() },
                                                                        tone: if net.default_action == "deny" { StatusTone::Warn } else { StatusTone::Ok }
                                                                    }
                                                                }
                                                            }
                                                            div { class: "meter ok", i { style: "width: {pct}%;" } }
                                                            div { class: "stats",
                                                                span { small { "Devices" } b { "{online}/{total}" } }
                                                                span { small { "Tunnels" } b { "{net_tunnels}" } }
                                                                span { small { "Serves" } b { "{net_serves}" } }
                                                            }
                                                            div { class: "cidr-row",
                                                                code { "{net.cidr}" }
                                                                span { class: "mute", "MTU {net.mtu} · {org_slug} · v{net.version}" }
                                                                CopyButton { text: net.cidr.clone(), title: "Copy CIDR".to_owned() }
                                                            }
                                                            div { class: "card-actions",
                                                                span { class: "mute", "{total}/254 IPv4 allocated" }
                                                                div { class: "inline-actions",
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "ghost small",
                                                                        onclick: move |_| {
                                                                            if inspected_net().as_deref() == Some(nid_inspect.as_str()) {
                                                                                inspected_net.set(None);
                                                                            } else {
                                                                                inspected_net.set(Some(nid_inspect.clone()));
                                                                            }
                                                                        },
                                                                        Icon { name: "overview".to_owned(), size: 13 }
                                                                        " Inspect"
                                                                    }
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "ghost small",
                                                                        onclick: move |_| {
                                                                            let client = c_enroll.clone();
                                                                            let req = MintEnrollTokenReq {
                                                                                organization_id: oid_enroll.clone(),
                                                                                network_id: nid_enroll.clone(),
                                                                                tags: Vec::new(),
                                                                                ttl_seconds: 3600,
                                                                            };
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.mint_enroll_token(&client, req).await {
                                                                                    Ok(_) => on_flash.call(Flash::success("Enrollment token minted")),
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                                store.set(st);
                                                                            });
                                                                        },
                                                                        Icon { name: "key".to_owned(), size: 13 }
                                                                        " Enroll"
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

                            if let Some(insp_id) = inspected_net() {
                                {
                                    let net_name = snap
                                        .networks
                                        .iter()
                                        .find(|n| n.id == insp_id)
                                        .map(|n| n.name.as_str())
                                        .unwrap_or(&insp_id);
                                    let net_devs: Vec<_> = snap
                                        .devices
                                        .iter()
                                        .filter(|d| d.network_id.as_deref() == Some(insp_id.as_str()))
                                        .collect();
                                    rsx! {
                                        section { class: "set",
                                            h3 { "Devices in {net_name}" span { class: "note", "{net_devs.len()}" } }
                                            div {
                                                if net_devs.is_empty() {
                                                    div { class: "empty mute", "No devices enrolled in this mesh." }
                                                } else {
                                                    table {
                                                        thead { tr { th { "device" } th { "IP" } th { "OS" } th { "status" } } }
                                                        tbody {
                                                            for d in net_devs {
                                                                tr {
                                                                    td { b { "{d.name}" } }
                                                                    td { code { "{d.assigned_ip.as_deref().unwrap_or(&d.tenant_ipv6)}" } }
                                                                    td { class: "mute", "{d.os.as_deref().unwrap_or(\"—\")}" }
                                                                    td { Badge { label: if d.agent_connected { "online" } else { "offline" }, tone: if d.agent_connected { StatusTone::Ok } else { StatusTone::None } } }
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

                        if active_tab == "devices" {
                            div { class: "toolbar",
                                div { class: "joined",
                                    input {
                                        placeholder: "Search hostname, IP, or endpoint…",
                                        value: "{current.search_query}",
                                        oninput: move |e| store.write().search_query = e.value(),
                                    }
                                    button { r#type: "button", class: "ghost", aria_label: "Search",
                                        Icon { name: "search".to_owned(), size: 15 }
                                    }
                                }
                            }
                            div { class: "filter-pills",
                                for f in ["all", "online", "offline"] {
                                    {
                                        let active = current.device_filter == f;
                                        let fv = f.to_owned();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: if active { "fpill on" } else { "fpill" },
                                                onclick: move |_| store.write().device_filter = fv.clone(),
                                                "{f}"
                                            }
                                        }
                                    }
                                }
                            }
                            section { class: "set",
                                h3 { "Mesh devices" span { class: "note", "{current.filtered_devices().len()}" } }
                                div {
                                    table {
                                        thead { tr { th { "device" } th { "IP" } th { "status" } th { class: "num", "posture" } } }
                                        tbody {
                                            for d in current.filtered_devices() {
                                                {
                                                    let eid = d.endpoint_id.clone();
                                                    let c = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td {
                                                                span { class: "peer-link", "{d.name}" }
                                                                span { class: "sub", code { "{d.endpoint_id}" } }
                                                            }
                                                            td { code { "{d.assigned_ip.as_deref().unwrap_or(&d.tenant_ipv6)}" } }
                                                            td { Badge { label: if d.agent_connected { "online" } else { "offline" }, tone: if d.agent_connected { StatusTone::Ok } else { StatusTone::None } } }
                                                            td { class: "num",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        let client = c.clone();
                                                                        let req = PostureRecheckReq { endpoint_id: eid.clone() };
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.recheck_posture(&client, req).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Recheck"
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

                        if active_tab == "tunnels" {
                            {
                                let esub = expose_subtab();
                                rsx! {
                                    div { class: "filter-pills",
                                        for (key, label, cnt) in [
                                            ("tunnels", "Tunnels", snap.tunnels.len()),
                                            ("serves", "Serves", snap.serves.len()),
                                            ("ssh", "SSH Sessions", snap.ssh_sessions.len()),
                                            ("transfers", "Transfers", snap.transfers.len()),
                                        ] {
                                            {
                                                let k = key.to_owned();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        class: if esub == key { "fpill on" } else { "fpill" },
                                                        onclick: move |_| expose_subtab.set(k.clone()),
                                                        "{label} " b { "{cnt}" }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    if esub == "tunnels" {
                                        section { class: "set",
                                            h3 { "Tunnels" span { class: "note", "{snap.tunnels.len()}" } }
                                            div {
                                                if snap.tunnels.is_empty() {
                                                    div { class: "empty mute", "No tunnels configured." }
                                                } else {
                                                    table {
                                                        thead { tr { th { "hostname" } th { "proto" } th { class: "num", "port" } th { "status" } th { "" } } }
                                                        tbody {
                                                            for t in &snap.tunnels {
                                                                {
                                                                    let tid = t.id.clone();
                                                                    let c = transport.clone();
                                                                    rsx! {
                                                                        tr {
                                                                            td { code { "{t.public_hostname}" } }
                                                                            td { "{t.protocol}" }
                                                                            td { class: "num", "{t.local_port}" }
                                                                            td { Badge { label: t.status.clone(), tone: if t.status == "active" { StatusTone::Ok } else { StatusTone::None } } }
                                                                            td { class: "num",
                                                                                if t.status == "active" {
                                                                                    ConfirmButton {
                                                                                        label: "Stop".to_owned(),
                                                                                        on_confirm: move |_| {
                                                                                            let client = c.clone();
                                                                                            let req = StopTunnelReq { tunnel_id: tid.clone() };
                                                                                            spawn(async move {
                                                                                                let mut st = store.read().clone();
                                                                                                match st.stop_tunnel(&client, req).await {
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

                                    if esub == "serves" {
                                        section { class: "set",
                                            h3 { "Mesh serves" span { class: "note", "{snap.serves.len()}" } }
                                            div {
                                                if snap.serves.is_empty() {
                                                    div { class: "empty mute", "No mesh serves active." }
                                                } else {
                                                    table {
                                                        thead { tr { th { "internal host" } th { class: "num", "port" } th { "status" } th { "" } } }
                                                        tbody {
                                                            for s in &snap.serves {
                                                                {
                                                                    let sid = s.id.clone();
                                                                    let c = transport.clone();
                                                                    rsx! {
                                                                        tr {
                                                                            td { code { "{s.internal_hostname}" } }
                                                                            td { class: "num", "{s.local_port}" }
                                                                            td { Badge { label: s.status.clone(), tone: if s.status == "active" { StatusTone::Ok } else { StatusTone::None } } }
                                                                            td { class: "num",
                                                                                if s.status == "active" {
                                                                                    ConfirmButton {
                                                                                        label: "Stop".to_owned(),
                                                                                        on_confirm: move |_| {
                                                                                            let client = c.clone();
                                                                                            let req = StopServeReq { serve_id: sid.clone() };
                                                                                            spawn(async move {
                                                                                                let mut st = store.read().clone();
                                                                                                match st.stop_serve(&client, req).await {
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

                                    if esub == "ssh" {
                                        section { class: "set",
                                            h3 { "SSH sessions" span { class: "note", "{snap.ssh_sessions.len()}" } }
                                            div {
                                                if snap.ssh_sessions.is_empty() {
                                                    div { class: "empty mute", "No SSH sessions recorded." }
                                                } else {
                                                    table {
                                                        thead { tr { th { "session" } th { "target user" } th { "status" } th { class: "num", "actions" } } }
                                                        tbody {
                                                            for s in &snap.ssh_sessions {
                                                                {
                                                                    let sid_kill = s.id.clone();
                                                                    let sid_play = s.id.clone();
                                                                    let c1 = transport.clone();
                                                                    let c2 = transport.clone();
                                                                    rsx! {
                                                                        tr {
                                                                            td { code { "{s.id}" } }
                                                                            td { "{s.target_user}" }
                                                                            td { Badge { label: s.status.clone(), tone: if s.status == "active" { StatusTone::Ok } else { StatusTone::None } } }
                                                                            td { class: "num",
                                                                                div { class: "inline-actions",
                                                                                    if s.status == "active" {
                                                                                        ConfirmButton {
                                                                                            label: "Kill".to_owned(),
                                                                                            on_confirm: move |_| {
                                                                                                let client = c1.clone();
                                                                                                let req = KillSshReq { session_id: sid_kill.clone(), reason: None };
                                                                                                spawn(async move {
                                                                                                    let mut st = store.read().clone();
                                                                                                    match st.kill_ssh(&client, req).await {
                                                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                                    }
                                                                                                    store.set(st);
                                                                                                });
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                    if s.recorded {
                                                                                        button {
                                                                                            r#type: "button",
                                                                                            class: "ghost small",
                                                                                            onclick: move |_| {
                                                                                                let client = c2.clone();
                                                                                                let id = sid_play.clone();
                                                                                                spawn(async move {
                                                                                                    let mut st = store.read().clone();
                                                                                                    match st.load_ssh_recording(&client, &id).await {
                                                                                                        Ok(_) => store.set(st),
                                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                                    }
                                                                                                });
                                                                                            },
                                                                                            "Playback"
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
                                        if let Some(rec) = &current.active_recording {
                                            section { class: "set",
                                                h3 { "Recording {rec.session_id} ({rec.format})" }
                                                div { pre { class: "logview", "{rec.content}" } }
                                            }
                                        }
                                    }

                                    if esub == "transfers" {
                                        section { class: "set",
                                            h3 { "File transfers" span { class: "note", "{snap.transfers.len()}" } }
                                            div {
                                                if snap.transfers.is_empty() {
                                                    div { class: "empty mute", "No file transfers." }
                                                } else {
                                                    table {
                                                        thead { tr { th { "file" } th { class: "num", "size" } th { "status" } th { class: "num", "actions" } } }
                                                        tbody {
                                                            for tr_item in &snap.transfers {
                                                                {
                                                                    let tid1 = tr_item.id.clone();
                                                                    let tid2 = tr_item.id.clone();
                                                                    let c1 = transport.clone();
                                                                    let c2 = transport.clone();
                                                                    rsx! {
                                                                        tr {
                                                                            td { "{tr_item.filename}" }
                                                                            td { class: "num", "{format_bytes(tr_item.size_bytes)}" }
                                                                            td { Badge { label: tr_item.status.clone(), tone: StatusTone::Ok } }
                                                                            td { class: "num",
                                                                                if tr_item.status == "pending" {
                                                                                    div { class: "inline-actions",
                                                                                        button {
                                                                                            r#type: "button",
                                                                                            class: "small",
                                                                                            onclick: move |_| {
                                                                                                let client = c1.clone();
                                                                                                let req = TransferActionReq { transfer_id: tid1.clone() };
                                                                                                spawn(async move {
                                                                                                    let mut st = store.read().clone();
                                                                                                    match st.accept_transfer(&client, req).await {
                                                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                                    }
                                                                                                    store.set(st);
                                                                                                });
                                                                                            },
                                                                                            "Accept"
                                                                                        }
                                                                                        button {
                                                                                            r#type: "button",
                                                                                            class: "danger small",
                                                                                            onclick: move |_| {
                                                                                                let client = c2.clone();
                                                                                                let req = TransferActionReq { transfer_id: tid2.clone() };
                                                                                                spawn(async move {
                                                                                                    let mut st = store.read().clone();
                                                                                                    match st.reject_transfer(&client, req).await {
                                                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                                    }
                                                                                                    store.set(st);
                                                                                                });
                                                                                            },
                                                                                            "Reject"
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

                        if active_tab == "edges" {
                            section { class: "set",
                                h3 { "Edges" span { class: "note", "{snap.edges.len()}" } }
                                div {
                                    if snap.edges.is_empty() {
                                        div { class: "empty mute", "No edges registered." }
                                    } else {
                                        table {
                                            thead { tr { th { "name" } th { "domain" } th { "region" } th { class: "num", "tunnels" } th { "status" } } }
                                            tbody {
                                                for e in &snap.edges {
                                                    tr {
                                                        td { b { "{e.name}" } }
                                                        td { code { "{e.domain}" } }
                                                        td { class: "mute", "{e.region}" }
                                                        td { class: "num", "{e.active_tunnels} / {e.capacity_limit}" }
                                                        td { Badge { label: e.status.clone(), tone: if e.status == "healthy" || e.status == "online" { StatusTone::Ok } else { StatusTone::Warn } } }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            section { class: "set",
                                h3 { "Relays" span { class: "note", "{snap.relays.len()}" } }
                                div {
                                    if snap.relays.is_empty() {
                                        div { class: "empty mute", "No relays registered." }
                                    } else {
                                        table {
                                            thead { tr { th { "name" } th { "URL" } th { "region" } th { "status" } } }
                                            tbody {
                                                for r in &snap.relays {
                                                    tr {
                                                        td { b { "{r.name}" } }
                                                        td { code { "{r.url}" } }
                                                        td { class: "mute", "{r.region}" }
                                                        td { Badge { label: r.status.clone(), tone: if r.status == "healthy" || r.status == "online" { StatusTone::Ok } else { StatusTone::Warn } } }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            section { class: "set",
                                h3 { "Domains" span { class: "note", "{snap.domains.len()}" } }
                                div {
                                    if snap.domains.is_empty() {
                                        div { class: "empty mute", "No domains registered." }
                                    } else {
                                        table {
                                            thead { tr { th { "domain" } th { "TLS" } th { "verified" } } }
                                            tbody {
                                                for dom in &snap.domains {
                                                    tr {
                                                        td { code { "{dom.domain}" } }
                                                        td { "{dom.tls_mode}" }
                                                        td { Badge { label: if dom.verified { "verified" } else { "pending" }, tone: if dom.verified { StatusTone::Ok } else { StatusTone::Warn } } }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if active_tab == "posture" {
                            if let Some(minted) = &current.last_minted {
                                div { class: "token-banner",
                                    div { class: "tb-head",
                                        b { StatusDot { tone: StatusTone::Ok } "{minted.kind}" }
                                    }
                                    div { class: "cmd",
                                        CopyButton { text: minted.token.clone(), title: "Copy token".to_owned() }
                                        pre { "{minted.token}" }
                                    }
                                }
                            }
                            if !snap.policies.is_empty() {
                                section { class: "set",
                                    h3 { "ACL Policies" span { class: "note", "{snap.policies.len()}" } }
                                    div {
                                        table {
                                            thead { tr { th { "name" } th { "action" } th { "src → dst" } th { "proto/ports" } } }
                                            tbody {
                                                for p in &snap.policies {
                                                    tr {
                                                        td { b { "{p.name}" } }
                                                        td { Badge { label: p.action.clone(), tone: if p.action == "allow" { StatusTone::Ok } else { StatusTone::Warn } } }
                                                        td { code { "{p.src} → {p.dst}" } }
                                                        td { class: "mute", "{p.protocol} {p.ports}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            section { class: "set",
                                h3 { "Mint enrollment or service token" }
                                div {
                                    div { class: "tb",
                                        input { placeholder: "org-id", value: "{enroll_org}", oninput: move |e| enroll_org.set(e.value()) }
                                        input { placeholder: "network-id", value: "{enroll_net}", oninput: move |e| enroll_net.set(e.value()) }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let req = MintEnrollTokenReq {
                                                            organization_id: enroll_org(),
                                                            network_id: enroll_net(),
                                                            tags: Vec::new(),
                                                            ttl_seconds: 3600,
                                                        };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.mint_enroll_token(&client, req).await {
                                                                Ok(_) => on_flash.call(Flash::success("Enrollment token minted")),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Mint enroll token"
                                                }
                                            }
                                        }
                                    }
                                    div { class: "tb",
                                        select { value: "{svc_kind}", onchange: move |e| svc_kind.set(e.value()),
                                            option { value: "relay", "relay" }
                                            option { value: "edge", "edge" }
                                            option { value: "token", "pq-auth-token" }
                                        }
                                        input { placeholder: "name", value: "{svc_name}", oninput: move |e| svc_name.set(e.value()) }
                                        {
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let req = MintServiceTokenReq {
                                                            kind: svc_kind(),
                                                            name: svc_name(),
                                                            region: None,
                                                            url: None,
                                                            ttl_seconds: Some(86400),
                                                        };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.mint_service_token(&client, req).await {
                                                                Ok(_) => on_flash.call(Flash::success("Service token minted")),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Mint token"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if active_tab == "topology" {
                            div { class: "mesh-grid",
                                for net in &snap.networks {
                                    {
                                        let net_devs: Vec<_> = snap.devices.iter().filter(|d| d.network_id.as_deref() == Some(net.id.as_str())).collect();
                                        let online = net_devs.iter().filter(|d| d.agent_connected).count();
                                        rsx! {
                                            div { class: "mesh-card",
                                                div { class: "head",
                                                    span { class: "name", "{net.name}" }
                                                    Badge { label: format!("{online}/{} online", net_devs.len()), tone: StatusTone::Ok }
                                                }
                                                div { class: "cidr-row",
                                                    code { "{net.cidr}" }
                                                    span { class: "mute", "MTU {net.mtu}" }
                                                }
                                                for d in net_devs {
                                                    div { style: "display:flex;justify-content:space-between;font-size:var(--site-font-small);padding:4px 0;border-top:1px solid var(--border)",
                                                        span { StatusDot { tone: if d.agent_connected { StatusTone::Ok } else { StatusTone::None } } "{d.name}" }
                                                        code { "{d.assigned_ip.as_deref().unwrap_or(&d.tenant_ipv6)}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if active_tab == "audit" {
                            section { class: "set",
                                h3 { "Audit log" span { class: "note", "{snap.audit_logs.len()}" } }
                                div {
                                    if snap.audit_logs.is_empty() {
                                        div { class: "empty mute", "No audit events recorded." }
                                    } else {
                                        table {
                                            thead { tr { th { "when" } th { "actor" } th { "action" } th { "resource" } th { "outcome" } } }
                                            tbody {
                                                for ev in &snap.audit_logs {
                                                    tr {
                                                        td { class: "mute nowrap", "{ev.time}" }
                                                        td { "{ev.actor}" }
                                                        td { code { "{ev.action}" } }
                                                        td { class: "mute", "{ev.resource}" }
                                                        td { Badge { label: ev.outcome.clone(), tone: if ev.outcome == "ok" || ev.outcome == "allow" { StatusTone::Ok } else { StatusTone::Warn } } }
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

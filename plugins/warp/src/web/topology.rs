//! Dual-plane Interactive Topology Graph v2: zoomable SVG, filters, link telemetry, and Inspector card.

use super::{KpiStrip, WarpRoute, device_pill_info};
use crate::protocol::{WarpSnapshot, fmt_when, short_id};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::kit::{Badge, PageBand, StatusDot};
use halo_protocol::StatusTone;

#[derive(Clone, PartialEq, Eq)]
enum SelectedNode {
    Device(String),
    Network(String),
    Edge(String),
    P2p(String),
}

#[component]
pub fn TopologyView(snap: WarpSnapshot, on_navigate: EventHandler<WarpRoute>) -> Element {
    let mut plane = use_signal(|| "all".to_owned());
    let mut net_filter = use_signal(String::new);
    let mut status_filter = use_signal(|| "all".to_owned());
    let mut zoom = use_signal(|| 1.0f64);
    let mut selected = use_signal(|| {
        snap.devices
            .first()
            .map(|d| SelectedNode::Device(d.endpoint_id.clone()))
    });

    let cur_plane = plane();
    let cur_net = net_filter();
    let cur_status = status_filter();
    let cur_zoom = zoom();

    let show_managed = cur_plane != "p2p";
    let show_p2p = cur_plane != "managed" && cur_net.is_empty();

    let matches_status = |online: bool, pending: bool| -> bool {
        match cur_status.as_str() {
            "online" => online && !pending,
            "offline" => !online && !pending,
            "pending" => pending,
            _ => true,
        }
    };

    let shown_nets: Vec<_> = if show_managed {
        snap.networks
            .iter()
            .filter(|n| cur_net.is_empty() || n.id == cur_net)
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let shown_p2p: Vec<_> = if show_p2p {
        snap.direct_meshes.clone()
    } else {
        Vec::new()
    };

    // Dynamic vertical layout with no node caps
    let mut net_layouts: Vec<(usize, i32, Vec<crate::protocol::WarpDevice>)> = Vec::new();
    let mut cursor_y = 70i32;
    for (i, net) in shown_nets.iter().enumerate() {
        let devs: Vec<_> = snap
            .devices
            .iter()
            .filter(|d| d.network_id.as_deref() == Some(net.id.as_str()))
            .filter(|d| {
                let pending = d.membership_status.as_deref() == Some("pending");
                matches_status(d.agent_connected, pending)
            })
            .cloned()
            .collect();
        let rows = devs.len().max(1) as i32;
        let band_h = (rows * 34 + 34).max(110);
        let center_y = cursor_y + band_h / 2;
        net_layouts.push((i, center_y, devs));
        cursor_y += band_h + 16;
    }

    let managed_end_y = cursor_y.max(180);
    let edge_end_y = if show_managed {
        95 + (snap.edges.len() as i32) * 82
    } else {
        120
    };
    let mut p2p_cursor_y = managed_end_y.max(edge_end_y) + 45;
    let mut p2p_layouts: Vec<(usize, i32, Vec<crate::protocol::DirectPeer>)> = Vec::new();
    for (i, mesh) in shown_p2p.iter().enumerate() {
        let peers: Vec<_> = mesh
            .peers
            .iter()
            .filter(|p| matches_status(p.online, false))
            .cloned()
            .collect();
        let rows = peers.len().div_ceil(3).max(1) as i32;
        let band_h = (rows * 48 + 44).max(110);
        let center_y = p2p_cursor_y + band_h / 2;
        p2p_layouts.push((i, center_y, peers));
        p2p_cursor_y += band_h + 24;
    }

    let base_w = 980.0f64;
    let base_h = (p2p_cursor_y + 40).max(420) as f64;
    let vb_w = base_w / cur_zoom;
    let vb_h = base_h / cur_zoom;
    let vb_x = (base_w - vb_w) / 2.0;
    let vb_y = (base_h - vb_h) / 2.0;

    let hub_x = 115i32;
    let hub_y = net_layouts.first().map(|(_, cy, _)| *cy).unwrap_or(95);
    let max_net_y = net_layouts.last().map(|(_, cy, _)| *cy).unwrap_or(hub_y);
    let ctrl_label = snap
        .ops
        .control_url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .to_owned();

    let sel_now = selected();
    let zoom_pct = (cur_zoom * 100.0).round() as i32;

    rsx! {
        PageBand {
            title: "Topology".to_owned(),
            icon: "globe".to_owned(),
            summary: Some(rsx! {
                super::RefreshControls {}
                span { "{snap.networks.len()} managed · {snap.devices.len()} devices · {snap.direct_meshes.len()} direct P2P · {snap.edges.len()} edges" }
            }),
        }

        KpiStrip { snap: snap.clone() }

        section { class: "set",
            h3 { "Interactive Dual-Plane Topology" }
            div {
                div { class: "topo-controls",
                    div { class: "filter-pills", style: "margin: 0;",
                        for (k, lbl) in [("all", "All planes"), ("managed", "Managed"), ("p2p", "Direct P2P")] {
                            {
                                let key = k.to_owned();
                                let on = cur_plane == k;
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: if on { "fpill on" } else { "fpill" },
                                        onclick: move |_| plane.set(key.clone()),
                                        "{lbl}"
                                    }
                                }
                            }
                        }
                        select {
                            style: "height: 28px; font-size: var(--site-font-tiny); padding: 0 8px;",
                            value: "{cur_net}",
                            onchange: move |e| net_filter.set(e.value()),
                            option { value: "", "All networks" }
                            for n in &snap.networks {
                                option { value: "{n.id}", "{n.name}" }
                            }
                        }
                        for st in ["all", "online", "offline", "pending"] {
                            {
                                let s = st.to_owned();
                                let on = cur_status == st;
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: if on { "fpill on" } else { "fpill" },
                                        onclick: move |_| status_filter.set(s.clone()),
                                        "{st}"
                                    }
                                }
                            }
                        }
                    }
                    div { class: "zoom-group",
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| zoom.set((zoom() - 0.2).clamp(0.6, 2.2)),
                            "−"
                        }
                        span { class: "mute", style: "min-width: 44px; text-align: center; font-size: var(--site-font-tiny);", "{zoom_pct}%" }
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| zoom.set((zoom() + 0.2).clamp(0.6, 2.2)),
                            "+"
                        }
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| zoom.set(1.0),
                            "Reset"
                        }
                    }
                }

                div { class: "topo-layout",
                    div { class: "topo-wrap",
                        svg {
                            class: "topo-svg",
                            view_box: "{vb_x:.1} {vb_y:.1} {vb_w:.1} {vb_h:.1}",
                            role: "img",
                            "aria-label": "Warp Topology",

                            if show_managed {
                                // Managed control-plane and device links
                                for (idx, ny, devs) in &net_layouts {
                                    {
                                        let nx = 365i32;
                                        let hub_path = format!(
                                            "M {} {} C 245 {}, 245 {}, {} {}",
                                            hub_x + 95,
                                            hub_y,
                                            hub_y,
                                            *ny,
                                            nx - 80,
                                            *ny
                                        );
                                        let start_y = *ny - ((devs.len().saturating_sub(1) as i32) * 34) / 2;
                                        let _ = idx;
                                        rsx! {
                                            path { class: "topo-edge", d: "{hub_path}" }
                                            for (j, dev) in devs.iter().enumerate() {
                                                {
                                                    let dx = 620i32;
                                                    let dy = start_y + (j as i32) * 34;
                                                    let pm = snap.peer_metrics.iter().find(|m| m.from_endpoint_id == dev.endpoint_id);
                                                    let is_relayed = dev.path.as_deref() == Some("relay")
                                                        || pm.is_some_and(|m| m.direct == Some(false));
                                                    let cls = if !dev.agent_connected {
                                                        "topo-offline"
                                                    } else if is_relayed {
                                                        "topo-relay"
                                                    } else {
                                                        "topo-direct"
                                                    };
                                                    let rtt = pm.and_then(|m| m.latency_ms).or(dev.latency_ms);
                                                    let d_path = format!(
                                                        "M {} {} C 505 {}, 505 {}, {} {}",
                                                        nx + 80,
                                                        *ny,
                                                        *ny,
                                                        dy,
                                                        dx - 75,
                                                        dy
                                                    );
                                                    let mid_x = 505;
                                                    let mid_y = (*ny + dy) / 2 - 4;
                                                    rsx! {
                                                        path { class: "{cls}", d: "{d_path}" }
                                                        if is_relayed {
                                                            if let Some(ms) = rtt {
                                                                text { class: "topo-rtt-label", x: "{mid_x}", y: "{mid_y}", "{ms:.0}ms" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Public edge links
                                for (idx, _edge) in snap.edges.iter().enumerate() {
                                    {
                                        let ex = 865i32;
                                        let ey = 95 + (idx as i32) * 82;
                                        let start_y = ey.min(max_net_y);
                                        let e_path = format!(
                                            "M 700 {} C 745 {}, 745 {}, {} {}",
                                            start_y,
                                            ey,
                                            ey,
                                            ex - 85,
                                            ey
                                        );
                                        rsx! { path { class: "topo-edge", d: "{e_path}" } }
                                    }
                                }
                            }

                            // Direct P2P links
                            for (_, my, peers) in &p2p_layouts {
                                {
                                    let mx = 160i32;
                                    let rows = peers.len().div_ceil(3).max(1) as i32;
                                    let top_y = *my - ((rows - 1) * 48) / 2;
                                    rsx! {
                                        for (pi, peer) in peers.iter().enumerate() {
                                            {
                                                let px = 420 + ((pi as i32) % 3) * 185;
                                                let py = top_y + ((pi as i32) / 3) * 48;
                                                let cls = if !peer.online {
                                                    "topo-offline"
                                                } else if peer.path == "relay" {
                                                    "topo-relay"
                                                } else {
                                                    "topo-p2p"
                                                };
                                                let p_path = format!(
                                                    "M {} {} C 300 {}, 300 {}, {} {}",
                                                    mx + 95,
                                                    *my,
                                                    *my,
                                                    py,
                                                    px - 75,
                                                    py
                                                );
                                                rsx! { path { class: "{cls}", d: "{p_path}" } }
                                            }
                                        }
                                    }
                                }
                            }

                            if show_managed {
                                // Control Plane hub node
                                g {
                                    rect {
                                        class: "topo-node hub",
                                        x: "{hub_x - 95}",
                                        y: "{hub_y - 30}",
                                        width: "190",
                                        height: "60",
                                        rx: "10",
                                    }
                                    circle {
                                        class: if snap.ops.readyz.status == "ready" || snap.ops.readyz.status == "ok" { "topo-dot-ok" } else { "topo-dot-warn" },
                                        cx: "{hub_x - 78}",
                                        cy: "{hub_y - 8}",
                                        r: "5",
                                    }
                                    text { class: "topo-label", x: "{hub_x - 66}", y: "{hub_y - 3}", "Control Plane" }
                                    text { class: "topo-sub", x: "{hub_x - 78}", y: "{hub_y + 15}", "{ctrl_label}" }
                                }

                                // Managed Network and Device nodes
                                for (idx, ny, devs) in &net_layouts {
                                    {
                                        let net = &shown_nets[*idx];
                                        let nx = 365i32;
                                        let nid = net.id.clone();
                                        let nid_sel = net.id.clone();
                                        let is_net_sel = sel_now == Some(SelectedNode::Network(net.id.clone()));
                                        let def_act = if net.default_action.is_empty() { "allow" } else { net.default_action.as_str() };
                                        let start_y = *ny - ((devs.len().saturating_sub(1) as i32) * 34) / 2;
                                        rsx! {
                                            g {
                                                style: "cursor: pointer;",
                                                onclick: move |_| selected.set(Some(SelectedNode::Network(nid_sel.clone()))),
                                                ondoubleclick: move |_| {
                                                    on_navigate.call(WarpRoute::ManagedMesh {
                                                        id: nid.clone(),
                                                        tab: "devices".to_owned(),
                                                    });
                                                },
                                                rect {
                                                    class: if is_net_sel { "topo-node hub selected" } else { "topo-node hub" },
                                                    x: "{nx - 80}",
                                                    y: "{*ny - 26}",
                                                    width: "160",
                                                    height: "52",
                                                    rx: "8",
                                                }
                                                text { class: "topo-label", x: "{nx - 66}", y: "{*ny - 4}", "{net.name}" }
                                                text { class: "topo-sub", x: "{nx - 66}", y: "{*ny + 14}", "{net.cidr} · {def_act}" }
                                            }

                                            for (j, dev) in devs.iter().enumerate() {
                                                {
                                                    let dx = 620i32;
                                                    let dy = start_y + (j as i32) * 34;
                                                    let dot_cls = if dev.membership_status.as_deref() == Some("pending") {
                                                        "topo-dot-warn"
                                                    } else if dev.agent_connected {
                                                        "topo-dot-ok"
                                                    } else {
                                                        "topo-dot-none"
                                                    };
                                                    let dname = if dev.name.is_empty() {
                                                        short_id(&dev.endpoint_id, 8)
                                                    } else {
                                                        short_id(&dev.name, 14)
                                                    };
                                                    let last_oct = dev
                                                        .assigned_ip
                                                        .as_deref()
                                                        .and_then(|ip| ip.rsplit('.').next())
                                                        .unwrap_or("");
                                                    let ep_sel = dev.endpoint_id.clone();
                                                    let ep_nav = dev.endpoint_id.clone();
                                                    let is_dev_sel = sel_now == Some(SelectedNode::Device(dev.endpoint_id.clone()));
                                                    rsx! {
                                                        g {
                                                            style: "cursor: pointer;",
                                                            onclick: move |_| selected.set(Some(SelectedNode::Device(ep_sel.clone()))),
                                                            ondoubleclick: move |_| {
                                                                on_navigate.call(WarpRoute::DeviceDetail { id: ep_nav.clone() });
                                                            },
                                                            rect {
                                                                class: if is_dev_sel { "topo-node selected" } else { "topo-node" },
                                                                x: "{dx - 75}",
                                                                y: "{dy - 13}",
                                                                width: "155",
                                                                height: "26",
                                                                rx: "6",
                                                            }
                                                            circle {
                                                                class: "{dot_cls}",
                                                                cx: "{dx - 63}",
                                                                cy: "{dy}",
                                                                r: "4",
                                                            }
                                                            text { class: "topo-sub", x: "{dx - 53}", y: "{dy + 4}", "{dname} · .{last_oct}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Public Edge nodes
                                for (idx, edge) in snap.edges.iter().enumerate() {
                                    {
                                        let ex = 865i32;
                                        let ey = 95 + (idx as i32) * 82;
                                        let dot_cls = match edge.status.as_str() {
                                            "healthy" | "online" => "topo-dot-ok",
                                            "pending" => "topo-dot-warn",
                                            _ => "topo-dot-fail",
                                        };
                                        let eid_sel = edge.id.clone();
                                        let is_ed_sel = sel_now == Some(SelectedNode::Edge(edge.id.clone()));
                                        rsx! {
                                            g {
                                                style: "cursor: pointer;",
                                                onclick: move |_| selected.set(Some(SelectedNode::Edge(eid_sel.clone()))),
                                                rect {
                                                    class: if is_ed_sel { "topo-node selected" } else { "topo-node" },
                                                    x: "{ex - 85}",
                                                    y: "{ey - 24}",
                                                    width: "170",
                                                    height: "48",
                                                    rx: "8",
                                                }
                                                circle {
                                                    class: "{dot_cls}",
                                                    cx: "{ex - 71}",
                                                    cy: "{ey - 5}",
                                                    r: "4.5",
                                                }
                                                text { class: "topo-label", x: "{ex - 60}", y: "{ey - 1}", "{edge.name}" }
                                                text { class: "topo-sub", x: "{ex - 71}", y: "{ey + 15}", "*.{edge.domain} ({edge.active_tunnels})" }
                                            }
                                        }
                                    }
                                }
                            }

                            // Direct P2P Mesh and Peer nodes
                            for (idx, my, peers) in &p2p_layouts {
                                {
                                    let mesh = &shown_p2p[*idx];
                                    let mx = 160i32;
                                    let mname_sel = mesh.name.clone();
                                    let mname_nav = mesh.name.clone();
                                    let is_p2p_sel = sel_now == Some(SelectedNode::P2p(mesh.name.clone()));
                                    let rows = peers.len().div_ceil(3).max(1) as i32;
                                    let top_y = *my - ((rows - 1) * 48) / 2;
                                    rsx! {
                                        g {
                                            style: "cursor: pointer;",
                                            onclick: move |_| selected.set(Some(SelectedNode::P2p(mname_sel.clone()))),
                                            ondoubleclick: move |_| {
                                                on_navigate.call(WarpRoute::P2pMesh {
                                                    name: mname_nav.clone(),
                                                    tab: "peers".to_owned(),
                                                });
                                            },
                                            rect {
                                                class: if is_p2p_sel { "topo-node p2p-hub selected" } else { "topo-node p2p-hub" },
                                                x: "{mx - 95}",
                                                y: "{*my - 28}",
                                                width: "190",
                                                height: "56",
                                                rx: "10",
                                            }
                                            circle {
                                                class: "topo-dot-ok",
                                                cx: "{mx - 78}",
                                                cy: "{*my - 6}",
                                                r: "5",
                                            }
                                            text { class: "topo-label", x: "{mx - 66}", y: "{*my - 2}", "P2P: {mesh.name}" }
                                            text { class: "topo-sub", x: "{mx - 78}", y: "{*my + 15}", "{mesh.cidr} · {mesh.role}" }
                                        }

                                        for (pi, peer) in peers.iter().enumerate() {
                                            {
                                                let px = 420 + ((pi as i32) % 3) * 185;
                                                let py = top_y + ((pi as i32) / 3) * 48;
                                                let dot_cls = if peer.online { "topo-dot-ok" } else { "topo-dot-none" };
                                                let pname = short_id(&peer.hostname, 12);
                                                let last_oct = peer.ip.rsplit('.').next().unwrap_or("");
                                                rsx! {
                                                    g {
                                                        rect {
                                                            class: "topo-node",
                                                            x: "{px - 75}",
                                                            y: "{py - 15}",
                                                            width: "150",
                                                            height: "30",
                                                            rx: "6",
                                                        }
                                                        circle {
                                                            class: "{dot_cls}",
                                                            cx: "{px - 62}",
                                                            cy: "{py}",
                                                            r: "4",
                                                        }
                                                        text { class: "topo-sub", x: "{px - 52}", y: "{py + 4}", "{pname} (.{last_oct})" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        div { class: "topo-legend",
                            span { StatusDot { tone: StatusTone::Ok } "Direct QUIC / Online" }
                            span { StatusDot { tone: StatusTone::Warn } "Relayed (dashed + RTT) / Pending" }
                            span { StatusDot { tone: StatusTone::None } "Offline" }
                        }
                    }

                    // Inspector card
                    aside { class: "topo-inspector",
                        match sel_now {
                            Some(SelectedNode::Device(ep_id)) => {
                                if let Some(dev) = snap.devices.iter().find(|d| d.endpoint_id == ep_id) {
                                    let (st_lbl, st_tone) = device_pill_info(dev);
                                    let dev_tunnels = snap.tunnels.iter().filter(|t| t.endpoint_id == dev.endpoint_id && t.status == "active").count();
                                    let dev_serves = snap.serves.iter().filter(|s| s.endpoint_id == dev.endpoint_id && s.status == "active").count();
                                    let ha_groups: Vec<_> = snap
                                        .node_groups
                                        .iter()
                                        .filter(|g| g.ha_enabled && g.active_endpoint_id.as_deref() == Some(dev.endpoint_id.as_str()))
                                        .map(|g| g.name.clone())
                                        .collect();
                                    let metrics: Vec<_> = snap
                                        .peer_metrics
                                        .iter()
                                        .filter(|m| m.from_endpoint_id == dev.endpoint_id)
                                        .collect();
                                    let total_tx: u64 = metrics.iter().map(|m| m.bytes_tx).sum();
                                    let total_rx: u64 = metrics.iter().map(|m| m.bytes_rx).sum();
                                    let avg_rtt = {
                                        let vals: Vec<f64> = metrics.iter().filter_map(|m| m.latency_ms).collect();
                                        if vals.is_empty() {
                                            dev.latency_ms
                                        } else {
                                            Some(vals.iter().sum::<f64>() / vals.len() as f64)
                                        }
                                    };
                                    let rtt_display = avg_rtt
                                        .map(|v| format!("{v:.1} ms"))
                                        .unwrap_or_else(|| "—".to_owned());
                                    let nav_id = dev.endpoint_id.clone();
                                    rsx! {
                                        div { class: "ti-head",
                                            b { "{dev.name}" }
                                            Badge { label: st_lbl, tone: st_tone }
                                        }
                                        div { class: "ti-kv",
                                            span { "IPv4" } code { "{dev.assigned_ip.as_deref().unwrap_or(\"—\")}" }
                                            span { "IPv6" } code { "{dev.tenant_ipv6}" }
                                            span { "OS" } span { "{dev.os.as_deref().unwrap_or(\"—\")}" }
                                            span { "RTT" } code { "{rtt_display}" }
                                            span { "TX / RX" } code { "{format_bytes(total_tx)} / {format_bytes(total_rx)}" }
                                            span { "Expose" } span { "{dev_tunnels} tunnels · {dev_serves} serves" }
                                        }
                                        if !ha_groups.is_empty() {
                                            div { class: "tag-list",
                                                for g in &ha_groups {
                                                    Badge { label: format!("HA leader: {g}"), tone: StatusTone::Ok }
                                                }
                                            }
                                        }
                                        if !dev.tags.is_empty() {
                                            div { class: "tag-list",
                                                for tg in &dev.tags {
                                                    Badge { label: format!("tag:{tg}"), tone: StatusTone::None }
                                                }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "small",
                                            onclick: move |_| on_navigate.call(WarpRoute::DeviceDetail { id: nav_id.clone() }),
                                            "Inspect device"
                                        }
                                    }
                                } else {
                                    rsx! { p { class: "mute", "Select any node in the graph to inspect telemetry." } }
                                }
                            }
                            Some(SelectedNode::Network(nid)) => {
                                if let Some(net) = snap.networks.iter().find(|n| n.id == nid) {
                                    let count = snap.devices.iter().filter(|d| d.network_id.as_deref() == Some(net.id.as_str())).count();
                                    let nav_id = net.id.clone();
                                    rsx! {
                                        div { class: "ti-head",
                                            b { "{net.name}" }
                                            Badge { label: "managed", tone: StatusTone::None }
                                        }
                                        div { class: "ti-kv",
                                            span { "CIDR" } code { "{net.cidr}" }
                                            span { "MTU" } code { "{net.mtu}" }
                                            span { "Default ACL" } code { "{net.default_action}" }
                                            span { "Devices" } span { "{count}" }
                                            span { "Version" } code { "v{net.version}" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "small",
                                            onclick: move |_| on_navigate.call(WarpRoute::ManagedMesh { id: nav_id.clone(), tab: "devices".to_owned() }),
                                            "Open mesh workspace"
                                        }
                                    }
                                } else {
                                    rsx! { p { class: "mute", "Network not found." } }
                                }
                            }
                            Some(SelectedNode::Edge(eid)) => {
                                if let Some(ed) = snap.edges.iter().find(|e| e.id == eid) {
                                    rsx! {
                                        div { class: "ti-head",
                                            b { "{ed.name}" }
                                            Badge { label: ed.status.clone(), tone: if ed.status == "healthy" || ed.status == "online" { StatusTone::Ok } else { StatusTone::Warn } }
                                        }
                                        div { class: "ti-kv",
                                            span { "Domain" } code { "*.{ed.domain}" }
                                            span { "Region" } span { "{ed.region}" }
                                            span { "Public IP" } code { "{ed.public_ip.as_deref().unwrap_or(\"—\")}" }
                                            span { "Capacity" } span { "{ed.active_tunnels} / {ed.capacity_limit}" }
                                            span { "Cert Expiry" } span { "{fmt_when(ed.cert_valid_until.as_deref())}" }
                                        }
                                    }
                                } else {
                                    rsx! { p { class: "mute", "Edge not found." } }
                                }
                            }
                            Some(SelectedNode::P2p(name)) => {
                                if let Some(mesh) = snap.direct_meshes.iter().find(|m| m.name == name) {
                                    let online = mesh.peers.iter().filter(|p| p.online).count();
                                    let mname = mesh.name.clone();
                                    rsx! {
                                        div { class: "ti-head",
                                            b { "P2P: {mesh.name}" }
                                            Badge { label: mesh.role.clone(), tone: StatusTone::Ok }
                                        }
                                        div { class: "ti-kv",
                                            span { "CIDR" } code { "{mesh.cidr}" }
                                            span { "Local IP" } code { "{mesh.local_ip}" }
                                            span { "Peers" } span { "{online}/{mesh.peers.len()} online" }
                                            span { "Firewall" } span { "{mesh.firewall_rules.len()} rules" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "small",
                                            onclick: move |_| on_navigate.call(WarpRoute::P2pMesh { name: mname.clone(), tab: "peers".to_owned() }),
                                            "Manage P2P mesh"
                                        }
                                    }
                                } else {
                                    rsx! { p { class: "mute", "P2P mesh not found." } }
                                }
                            }
                            None => rsx! {
                                b { "Node Inspector" }
                                p { class: "mute", "Click any network, device, edge, or P2P mesh in the topology graph to view telemetry, peer metrics, and quick actions." }
                            }
                        }
                    }
                }
            }
        }
    }
}

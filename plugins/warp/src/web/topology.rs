//! Dual-plane Topology view: KPI strip + interactive SVG control/mesh/edge/P2P graph.

use super::{KpiStrip, WarpRoute};
use crate::protocol::{WarpSnapshot, short_id};
use dioxus::prelude::*;
use halo_plugin::kit::{PageBand, StatusDot};
use halo_protocol::StatusTone;

#[component]
pub fn TopologyView(snap: WarpSnapshot, on_navigate: EventHandler<WarpRoute>) -> Element {
    let width = 940i32;
    let managed_rows = snap.networks.len().max(1) as i32;
    let p2p_rows = snap.direct_meshes.len() as i32;
    let height = (170 + managed_rows * 125 + p2p_rows * 135).max(420);

    let hub_x = 115i32;
    let hub_y = 95i32;
    let ctrl_label = snap
        .ops
        .control_url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .to_owned();
    let max_net_y = 100 + (snap.networks.len().saturating_sub(1) as i32) * 125;
    let p2p_base_y = 140 + managed_rows * 125;

    rsx! {
        PageBand {
            title: "Topology".to_owned(),
            icon: "globe".to_owned(),
            summary: Some(rsx! {
                span { "{snap.networks.len()} managed · {snap.direct_meshes.len()} direct P2P · {snap.edges.len()} edges" }
            }),
        }

        KpiStrip { snap: snap.clone() }

        section { class: "set",
            h3 { "Managed Control Plane & Direct P2P Topology" }
            div {
                div { class: "topo-wrap",
                    svg {
                        class: "topo-svg",
                        view_box: "0 0 {width} {height}",
                        role: "img",
                        "aria-label": "Warp Topology",

                        // Managed control-plane links
                        for (i, net) in snap.networks.iter().enumerate() {
                            {
                                let ny = 100 + (i as i32) * 125;
                                let nx = 365i32;
                                let net_devs: Vec<_> = snap
                                    .devices
                                    .iter()
                                    .filter(|d| d.network_id.as_deref() == Some(net.id.as_str()))
                                    .take(4)
                                    .collect();
                                let hub_path = format!(
                                    "M {} {} C 245 {}, 245 {}, {} {}",
                                    hub_x + 95,
                                    hub_y,
                                    hub_y,
                                    ny,
                                    nx - 80,
                                    ny
                                );
                                rsx! {
                                    path { class: "topo-edge", d: "{hub_path}" }
                                    for (j, dev) in net_devs.iter().enumerate() {
                                        {
                                            let dx = 610i32;
                                            let dy = ny - 32 + (j as i32) * 30;
                                            let cls = if dev.path.as_deref() == Some("relay") {
                                                "topo-relay"
                                            } else {
                                                "topo-edge"
                                            };
                                            let d_path = format!(
                                                "M {} {} C 500 {}, 500 {}, {} {}",
                                                nx + 80,
                                                ny,
                                                ny,
                                                dy,
                                                dx - 65,
                                                dy
                                            );
                                            rsx! { path { class: "{cls}", d: "{d_path}" } }
                                        }
                                    }
                                }
                            }
                        }

                        // Public edge links
                        for (idx, _edge) in snap.edges.iter().enumerate() {
                            {
                                let ex = 835i32;
                                let ey = 95 + (idx as i32) * 80;
                                let start_y = ey.min(max_net_y);
                                let e_path = format!(
                                    "M 680 {} C 725 {}, 725 {}, {} {}",
                                    start_y,
                                    ey,
                                    ey,
                                    ex - 85,
                                    ey
                                );
                                rsx! { path { class: "topo-edge", d: "{e_path}" } }
                            }
                        }

                        // Direct P2P links
                        for (idx, mesh) in snap.direct_meshes.iter().enumerate() {
                            {
                                let my = p2p_base_y + (idx as i32) * 130;
                                let mx = 160i32;
                                rsx! {
                                    for (pi, peer) in mesh.peers.iter().take(5).enumerate() {
                                        {
                                            let px = 420 + ((pi as i32) % 3) * 185;
                                            let py = my - 22 + ((pi as i32) / 3) * 48;
                                            let cls = if peer.path == "relay" {
                                                "topo-relay"
                                            } else {
                                                "topo-p2p"
                                            };
                                            let p_path = format!(
                                                "M {} {} C 300 {}, 300 {}, {} {}",
                                                mx + 95,
                                                my,
                                                my,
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
                                class: "topo-dot-ok",
                                cx: "{hub_x - 78}",
                                cy: "{hub_y - 8}",
                                r: "5",
                            }
                            text { class: "topo-label", x: "{hub_x - 66}", y: "{hub_y - 3}", "Control Plane" }
                            text { class: "topo-sub", x: "{hub_x - 78}", y: "{hub_y + 15}", "{ctrl_label}" }
                        }

                        // Managed Network and Device nodes
                        for (i, net) in snap.networks.iter().enumerate() {
                            {
                                let ny = 100 + (i as i32) * 125;
                                let nx = 365i32;
                                let nid = net.id.clone();
                                let def_act = if net.default_action.is_empty() { "allow" } else { net.default_action.as_str() };
                                let net_devs: Vec<_> = snap
                                    .devices
                                    .iter()
                                    .filter(|d| d.network_id.as_deref() == Some(net.id.as_str()))
                                    .take(4)
                                    .cloned()
                                    .collect();
                                rsx! {
                                    g {
                                        style: "cursor: pointer;",
                                        onclick: move |_| {
                                            on_navigate.call(WarpRoute::ManagedMesh {
                                                id: nid.clone(),
                                                tab: "devices".to_owned(),
                                            });
                                        },
                                        rect {
                                            class: "topo-node hub",
                                            x: "{nx - 80}",
                                            y: "{ny - 26}",
                                            width: "160",
                                            height: "52",
                                            rx: "8",
                                        }
                                        text { class: "topo-label", x: "{nx - 66}", y: "{ny - 4}", "{net.name}" }
                                        text { class: "topo-sub", x: "{nx - 66}", y: "{ny + 14}", "{net.cidr} · {def_act}" }
                                    }

                                    for (j, dev) in net_devs.iter().enumerate() {
                                        {
                                            let dx = 610i32;
                                            let dy = ny - 32 + (j as i32) * 30;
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
                                                short_id(&dev.name, 13)
                                            };
                                            let last_oct = dev
                                                .assigned_ip
                                                .as_deref()
                                                .and_then(|ip| ip.rsplit('.').next())
                                                .unwrap_or("");
                                            let ep = dev.endpoint_id.clone();
                                            rsx! {
                                                g {
                                                    style: "cursor: pointer;",
                                                    onclick: move |_| {
                                                        on_navigate.call(WarpRoute::DeviceDetail { id: ep.clone() });
                                                    },
                                                    rect {
                                                        class: "topo-node",
                                                        x: "{dx - 65}",
                                                        y: "{dy - 12}",
                                                        width: "135",
                                                        height: "24",
                                                        rx: "6",
                                                    }
                                                    circle {
                                                        class: "{dot_cls}",
                                                        cx: "{dx - 53}",
                                                        cy: "{dy}",
                                                        r: "4",
                                                    }
                                                    text { class: "topo-sub", x: "{dx - 43}", y: "{dy + 4}", "{dname} · {last_oct}" }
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
                                let ex = 835i32;
                                let ey = 95 + (idx as i32) * 80;
                                let dot_cls = match edge.status.as_str() {
                                    "healthy" => "topo-dot-ok",
                                    "pending" => "topo-dot-warn",
                                    _ => "topo-dot-fail",
                                };
                                rsx! {
                                    g {
                                        rect {
                                            class: "topo-node",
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

                        // Direct P2P Mesh and Peer nodes
                        for (idx, mesh) in snap.direct_meshes.iter().enumerate() {
                            {
                                let my = p2p_base_y + (idx as i32) * 130;
                                let mx = 160i32;
                                let mname = mesh.name.clone();
                                rsx! {
                                    g {
                                        style: "cursor: pointer;",
                                        onclick: move |_| {
                                            on_navigate.call(WarpRoute::P2pMesh {
                                                name: mname.clone(),
                                                tab: "peers".to_owned(),
                                            });
                                        },
                                        rect {
                                            class: "topo-node p2p-hub",
                                            x: "{mx - 95}",
                                            y: "{my - 28}",
                                            width: "190",
                                            height: "56",
                                            rx: "10",
                                        }
                                        circle {
                                            class: "topo-dot-ok",
                                            cx: "{mx - 78}",
                                            cy: "{my - 6}",
                                            r: "5",
                                        }
                                        text { class: "topo-label", x: "{mx - 66}", y: "{my - 2}", "P2P: {mesh.name}" }
                                        text { class: "topo-sub", x: "{mx - 78}", y: "{my + 15}", "{mesh.cidr} · {mesh.role}" }
                                    }

                                    for (pi, peer) in mesh.peers.iter().take(5).enumerate() {
                                        {
                                            let px = 420 + ((pi as i32) % 3) * 185;
                                            let py = my - 22 + ((pi as i32) / 3) * 48;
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
                                                    text { class: "topo-sub", x: "{px - 52}", y: "{py + 4}", "{pname} ({last_oct})" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "topo-legend",
                        span { StatusDot { tone: StatusTone::Ok } "Online / Direct QUIC" }
                        span { StatusDot { tone: StatusTone::Warn } "Pending / Relay Fallback" }
                        span { StatusDot { tone: StatusTone::None } "Offline" }
                    }
                }
            }
        }
    }
}

//! Dioxus web plugin for `warp` (meshes, devices, expose, edges, security, topology, admin).

mod devices;
mod edges;
mod expose;
mod meshes;
mod ops;
mod security;
mod topology;

use crate::protocol::{ADMINS_ONLY_MSG, MintedWarpToken, WarpDevice, WarpSnapshot, fmt_when};
use crate::state::{LoadState, WarpStore};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, CopyButton, PageBand, SshKeysPanel, StatusDot},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone};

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

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        let is_admin = session.is_some_and(|s| s.is_admin || s.identity.is_admin_for("warp"));
        if is_admin {
            self.nav_tabs()
        } else {
            Vec::new()
        }
    }

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        if is_admin {
            vec![
                ("ops".to_owned(), "Admin".to_owned()),
                ("sshkeys".to_owned(), "SSH Keys".to_owned()),
            ]
        } else {
            Vec::new()
        }
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        rsx! {
            WarpView {
                transport: host.transport,
                session: host.session,
                active_tab: host.active_tab,
                nav_seq: host.nav_seq,
                on_flash,
            }
        }
    }
}

/// Active sub-view drilldown within Warp (managed mesh, P2P mesh, or device detail).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum WarpRoute {
    #[default]
    Root,
    ManagedMesh {
        id: String,
        tab: String,
    },
    P2pMesh {
        name: String,
        tab: String,
    },
    DeviceDetail {
        id: String,
    },
    JumpTab {
        tab: String,
        sub: String,
    },
}

pub fn split_csv(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn device_pill_info(d: &WarpDevice) -> (&'static str, StatusTone) {
    match d.membership_status.as_deref() {
        Some("pending") => ("pending", StatusTone::Warn),
        Some("suspended") => ("suspended", StatusTone::Fail),
        _ if d.agent_connected => ("online", StatusTone::Ok),
        _ => ("offline", StatusTone::None),
    }
}

pub fn edge_tone(status: &str) -> StatusTone {
    match status {
        "healthy" | "online" => StatusTone::Ok,
        "pending" | "degraded" => StatusTone::Warn,
        _ => StatusTone::Fail,
    }
}

pub fn transfer_tone(status: &str) -> StatusTone {
    match status {
        "completed" => StatusTone::Ok,
        "pending" | "transferring" => StatusTone::Warn,
        _ => StatusTone::Fail,
    }
}

#[component]
pub fn PathBadge(path: Option<String>, latency_ms: Option<f64>) -> Element {
    let lat = latency_ms
        .map(|ms| format!(" {ms:.1}ms"))
        .unwrap_or_default();
    match path.as_deref() {
        Some("direct") => rsx! { Badge { label: format!("direct{lat}"), tone: StatusTone::Ok } },
        Some("relay") => rsx! { Badge { label: format!("relay{lat}"), tone: StatusTone::Warn } },
        _ => rsx! { span { class: "mute", "—" } },
    }
}

#[component]
pub fn IssuedBanner(minted: MintedWarpToken, on_dismiss: EventHandler<()>) -> Element {
    let cmd_text = if minted.command.is_empty() {
        minted.token.clone()
    } else {
        minted.command.clone()
    };
    let label = if minted.label.is_empty() {
        minted.kind.clone()
    } else {
        minted.label.clone()
    };
    rsx! {
        div { class: "token-banner",
            div { class: "tb-head",
                b {
                    StatusDot { tone: StatusTone::Ok }
                    "{label}"
                }
                div { class: "inline-actions",
                    if let Some(exp) = &minted.expires_at {
                        span { class: "mute", "expires {fmt_when(Some(exp.as_str()))}" }
                    }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| on_dismiss.call(()),
                        "Dismiss"
                    }
                }
            }
            if !minted.details.is_empty() {
                dl { class: "kv",
                    for (k, v) in &minted.details {
                        dt { "{k}" }
                        dd { code { "{v}" } }
                    }
                }
            }
            div { class: "cmd",
                CopyButton { text: cmd_text.clone(), title: "Copy".to_owned() }
                pre { "{cmd_text}" }
            }
        }
    }
}

#[component]
pub fn KpiStrip(snap: WarpSnapshot) -> Element {
    let p2p_peers: usize = snap.direct_meshes.iter().map(|m| m.peers.len()).sum();
    let p2p_online: usize = snap
        .direct_meshes
        .iter()
        .map(|m| m.peers.iter().filter(|p| p.online).count())
        .sum();
    let p2p_pending: usize = snap
        .direct_meshes
        .iter()
        .map(|m| m.pending_requests.len())
        .sum();
    let dev_pct = (snap.stats.devices_online * 100)
        .checked_div(snap.stats.devices_total)
        .unwrap_or(0);
    let p2p_pct = (p2p_online * 100).checked_div(p2p_peers).unwrap_or(0);
    let active_serves = snap.serves.iter().filter(|s| s.status == "active").count();
    let active_ssh = snap
        .ssh_sessions
        .iter()
        .filter(|s| s.status == "active")
        .count();
    let route_count = snap.subnet_routes.len() + snap.hostname_routes.len();
    let eval_total = snap.posture_evaluations.len();
    let compliant = snap
        .posture_evaluations
        .iter()
        .filter(|p| p.compliant)
        .count();
    let comp_pct = (compliant * 100).checked_div(eval_total).unwrap_or(100);
    let p2p_sub = if p2p_pending > 0 {
        format!("{p2p_online}/{p2p_peers} peers online · {p2p_pending} pending")
    } else {
        format!("{p2p_online}/{p2p_peers} peers online")
    };

    rsx! {
        div { class: "kpis",
            div { class: "kpi",
                span { class: "label", "Central Managed" }
                span { class: "val",
                    "{snap.stats.networks} "
                    Badge { label: "central", tone: StatusTone::None }
                }
                div { class: "meter ok", i { style: "width: {dev_pct}%;" } }
                span { class: "sub", "{snap.stats.devices_online}/{snap.stats.devices_total} devices online · {route_count} routes" }
            }
            div { class: "kpi",
                span { class: "label", "Direct P2P" }
                span { class: "val",
                    "{snap.direct_meshes.len()} "
                    Badge { label: "p2p", tone: StatusTone::Ok }
                }
                div { class: "meter ok", i { style: "width: {p2p_pct}%;" } }
                span { class: "sub", "{p2p_sub}" }
            }
            div { class: "kpi",
                span { class: "label", "Expose & Edges" }
                span { class: "val",
                    "{snap.stats.tunnels_active} "
                    span { class: "sub", "tunnels · {active_serves} serves" }
                }
                span { class: "sub", "{snap.stats.edges_healthy}/{snap.stats.edges_total} edges · {snap.domains.len()} domains · {active_ssh} SSH" }
            }
            div { class: "kpi",
                span { class: "label", "Security & Posture" }
                span { class: "val",
                    "{comp_pct}% "
                    span { class: "sub", "compliant" }
                }
                div {
                    class: if comp_pct == 100 { "meter ok" } else { "meter warn" },
                    i { style: "width: {comp_pct}%;" }
                }
                span { class: "sub", "{snap.stats.policies} ACL · {snap.posture_definitions.len()} checks · {snap.ops.posture_enforcement}" }
            }
        }
    }
}

#[component]
pub fn WarpView(
    transport: BrowserTransport,
    session: Option<SessionInfo>,
    active_tab: String,
    nav_seq: u64,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(WarpStore::default);
    let mut loaded = use_signal(|| false);
    let mut route = use_signal(WarpRoute::default);
    let mut last_seq = use_signal(|| nav_seq);
    let mut local_tab_override = use_signal(|| Option::<(String, String)>::None);

    let is_admin = session
        .as_ref()
        .is_none_or(|s| s.is_admin || s.identity.is_admin_for("warp"));

    if nav_seq != last_seq() {
        last_seq.set(nav_seq);
        route.set(WarpRoute::Root);
        local_tab_override.set(None);
    }

    let t_init = transport.clone();
    let admin_for_effect = is_admin;
    use_effect(move || {
        if admin_for_effect && !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&c).await;
                store.set(st);
            });
        }
    });

    if let Some(s) = &session
        && !(s.is_admin || s.identity.is_admin_for("warp"))
    {
        return rsx! {
            PageBand { title: "sign in".to_owned(), icon: "globe".to_owned() }
            div { class: "card", p { "{ADMINS_ONLY_MSG}" } }
        };
    }

    if active_tab == "sshkeys" && local_tab_override().is_none() {
        return rsx! {
            PageBand { title: "SSH Keys".to_owned(), icon: "key".to_owned() }
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    let current = store.read().clone();
    let effective_tab = local_tab_override()
        .map(|(t, _)| t)
        .unwrap_or_else(|| active_tab.clone());
    let initial_sub = local_tab_override().map(|(_, s)| s);

    let on_navigate = move |next: WarpRoute| match next {
        WarpRoute::JumpTab { tab, sub } => {
            route.set(WarpRoute::Root);
            local_tab_override.set(Some((tab, sub)));
        }
        other => {
            local_tab_override.set(None);
            route.set(other);
        }
    };

    match &current.snapshot {
        LoadState::Idle | LoadState::Loading => rsx! {
            PageBand { title: "Meshes".to_owned(), icon: "globe".to_owned() }
            div { class: "card empty", "Loading warp mesh snapshot…" }
        },
        LoadState::Error(e) => rsx! {
            PageBand { title: "Warp".to_owned(), icon: "globe".to_owned() }
            div { class: "flash fail", "{e}" }
        },
        LoadState::Ready(snap) => {
            let snap_owned = snap.clone();
            let minted_opt = current.last_minted.clone();
            let cur_route = route();

            match cur_route {
                WarpRoute::ManagedMesh { id, tab } => {
                    rsx! {
                        meshes::ManagedMeshWorkspace {
                            transport,
                            store,
                            snap: snap_owned,
                            net_id: id,
                            tab,
                            minted: minted_opt,
                            on_navigate,
                            on_flash,
                        }
                    }
                }
                WarpRoute::P2pMesh { name, tab } => {
                    rsx! {
                        meshes::P2pMeshWorkspace {
                            transport,
                            store,
                            snap: snap_owned,
                            mesh_name: name,
                            tab,
                            minted: minted_opt,
                            on_navigate,
                            on_flash,
                        }
                    }
                }
                WarpRoute::DeviceDetail { id } => {
                    rsx! {
                        devices::DeviceDetailView {
                            transport,
                            store,
                            snap: snap_owned,
                            endpoint_id: id,
                            minted: minted_opt,
                            on_navigate,
                            on_flash,
                        }
                    }
                }
                WarpRoute::Root | WarpRoute::JumpTab { .. } => match effective_tab.as_str() {
                    "devices" => rsx! {
                        devices::DevicesView {
                            transport,
                            store,
                            snap: snap_owned,
                            minted: minted_opt,
                            on_navigate,
                            on_flash,
                        }
                    },
                    "tunnels" => rsx! {
                        expose::ExposeView {
                            transport,
                            store,
                            snap: snap_owned,
                            initial_tab: initial_sub.unwrap_or_else(|| "tunnels".to_owned()),
                            minted: minted_opt,
                            on_navigate,
                            on_flash,
                        }
                    },
                    "edges" => rsx! {
                        edges::EdgesView {
                            transport,
                            store,
                            snap: snap_owned,
                            initial_tab: initial_sub.unwrap_or_else(|| "edges".to_owned()),
                            minted: minted_opt,
                            on_flash,
                        }
                    },
                    "posture" => rsx! {
                        security::SecurityView {
                            transport,
                            store,
                            snap: snap_owned,
                            initial_tab: initial_sub.unwrap_or_else(|| "policies".to_owned()),
                            minted: minted_opt,
                            on_navigate,
                            on_flash,
                        }
                    },
                    "topology" => rsx! {
                        topology::TopologyView {
                            snap: snap_owned,
                            on_navigate,
                        }
                    },
                    "ops" | "audit" => rsx! {
                        ops::OpsView {
                            transport,
                            store,
                            snap: snap_owned,
                            initial_tab: initial_sub.unwrap_or_else(|| {
                                if effective_tab == "audit" {
                                    "logs".to_owned()
                                } else {
                                    "system".to_owned()
                                }
                            }),
                            minted: minted_opt,
                            on_flash,
                        }
                    },
                    _ => rsx! {
                        meshes::MeshesOverview {
                            transport,
                            store,
                            snap: snap_owned,
                            minted: minted_opt,
                            on_navigate,
                            on_flash,
                        }
                    },
                },
            }
        }
    }
}

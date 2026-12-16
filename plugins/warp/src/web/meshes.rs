//! Meshes overview, 5-tab Managed Mesh workspace, and 4-tab Direct P2P Mesh workspace.

use super::{
    AgentConfigGenerator, IssuedBanner, KpiStrip, PathBadge, QuickEnrollWizard, WarpRoute,
    device_pill_info,
};
use crate::protocol::{
    AddHostnameRouteReq, AddP2pFirewallRuleReq, AddPolicyRuleReq, AddSubnetRouteReq,
    CreateNetworkReq, CreateP2pMeshReq, JoinP2pMeshReq, MintP2pInviteReq, MintedWarpToken,
    StopServeReq, StopTunnelReq, WarpSnapshot, cidr_usable_hosts, fmt_when, next_free_ipv4,
    short_id,
};
use crate::state::WarpStore;
use dioxus::prelude::*;
use halo_plugin::{
    kit::{
        Badge, BandTab, BarSegment, ConfirmButton, CopyButton, Icon, PageBand, SegmentedBar,
        StatusDot,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn MeshesOverview(
    open_create: bool,
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    minted: Option<MintedWarpToken>,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut mode = use_signal(|| "all".to_owned());

    let default_org = snap
        .organizations
        .first()
        .map(|o| o.slug.clone())
        .unwrap_or_default();
    let mut net_org = use_signal(move || default_org.clone());
    let mut net_name = use_signal(String::new);
    let mut net_cidr = use_signal(|| "10.72.0.0/24".to_owned());
    let mut net_mtu = use_signal(|| "1280".to_owned());
    let mut net_action = use_signal(|| "allow".to_owned());

    let mut p2p_name = use_signal(String::new);
    let mut p2p_cidr = use_signal(|| "10.88.1.0/24".to_owned());
    let mut p2p_host = use_signal(String::new);
    let mut p2p_open = use_signal(|| false);

    let mut join_code = use_signal(String::new);
    let mut join_host = use_signal(String::new);

    let pending_managed = snap
        .devices
        .iter()
        .filter(|d| d.membership_status.as_deref() == Some("pending"))
        .count();
    let pending_p2p: usize = snap
        .direct_meshes
        .iter()
        .map(|m| m.pending_requests.len())
        .sum();
    let pending_transfers = snap
        .transfers
        .iter()
        .filter(|t| t.status == "pending")
        .count();
    let pending_total = pending_managed + pending_p2p;

    let q_lc = query().trim().to_ascii_lowercase();
    let cur_mode = mode();
    let managed_shown: Vec<_> = if cur_mode == "p2p" {
        Vec::new()
    } else {
        snap.networks
            .iter()
            .filter(|n| {
                if q_lc.is_empty() {
                    return true;
                }
                let org_slug = snap
                    .organizations
                    .iter()
                    .find(|o| o.id == n.organization_id)
                    .map(|o| o.slug.as_str())
                    .unwrap_or("");
                format!("{} {} {}", n.name, n.cidr, org_slug)
                    .to_ascii_lowercase()
                    .contains(&q_lc)
            })
            .cloned()
            .collect()
    };
    let p2p_shown: Vec<_> = if cur_mode == "central" {
        Vec::new()
    } else {
        snap.direct_meshes
            .iter()
            .filter(|m| {
                q_lc.is_empty()
                    || format!("{} {} {}", m.name, m.cidr, m.role)
                        .to_ascii_lowercase()
                        .contains(&q_lc)
            })
            .cloned()
            .collect()
    };

    let ctrl_url = if snap.ops.control_url.is_empty() {
        format!("https://{}", snap.ops.edge_domain)
    } else {
        snap.ops.control_url.clone()
    };
    let total_meshes = snap.networks.len() + snap.direct_meshes.len();
    let central_count = snap.networks.len();
    let p2p_count = snap.direct_meshes.len();

    rsx! {
        PageBand {
            title: "Meshes".to_owned(),
            icon: "globe".to_owned(),
            summary: Some(rsx! {
                super::RefreshControls {}
                span { "{central_count} central · {p2p_count} P2P · {ctrl_url}" }
            }),
        }

        if let Some(m) = minted {
            IssuedBanner {
                minted: m,
                on_dismiss: move |_| store.write().last_minted = None,
            }
        }

        if pending_total > 0 || pending_transfers > 0 {
            div { class: "alert-banner",
                span {
                    StatusDot { tone: StatusTone::Warn }
                    b { "{pending_total} pending approval(s)" }
                    span {
                        " ({pending_managed} managed device, {pending_p2p} P2P join request"
                        if pending_transfers > 0 {
                            ", {pending_transfers} pending file transfer"
                        }
                        ")"
                    }
                }
                div { class: "inline-actions",
                    if pending_managed > 0 {
                        button {
                            r#type: "button",
                            class: "small",
                            onclick: move |_| {
                                store.write().device_filter = "pending".to_owned();
                                on_navigate.call(WarpRoute::JumpTab {
                                    tab: "devices".to_owned(),
                                    sub: String::new(),
                                });
                            },
                            "Review devices"
                        }
                    }
                    if pending_p2p > 0 {
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| mode.set("p2p".to_owned()),
                            "Review P2P"
                        }
                    }
                    if pending_transfers > 0 {
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| {
                                on_navigate.call(WarpRoute::JumpTab {
                                    tab: "tunnels".to_owned(),
                                    sub: "transfers".to_owned(),
                                });
                            },
                            "Review transfers"
                        }
                    }
                }
            }
        }

        KpiStrip { snap: snap.clone() }

        div { class: "toolbar",
            halo_plugin::kit::FilterField {
                    placeholder: "Filter meshes by name or CIDR…",
                    value: "{query}",
                    on_filter: move |value| query.set(value),
                }

            details { class: "reveal", open: open_create,
                summary {
                    Icon { name: "plus".to_owned(), size: 15 }
                    "New managed mesh"
                }
                div { class: "panel",
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            let fallback_org = snap.organizations.first().map(|o| o.slug.clone()).unwrap_or_default();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let org_val = if net_org().is_empty() { fallback_org.clone() } else { net_org() };
                                let req = CreateNetworkReq {
                                    org: org_val,
                                    name: net_name(),
                                    cidr: net_cidr(),
                                    mtu: net_mtu().parse().unwrap_or(1280),
                                    default_action: net_action(),
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.create_network(&client, req).await {
                                        Ok(res) => {
                                            net_name.set(String::new());
                                            on_flash.call(Flash::success(res.message));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        div { class: "fields",
                            label { "organization" }
                            select {
                                value: "{net_org}",
                                onchange: move |e| net_org.set(e.value()),
                                for o in &snap.organizations {
                                    option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                }
                            }
                            label { "name" }
                            input {
                                required: true,
                                placeholder: "prod",
                                value: "{net_name}",
                                oninput: move |e| net_name.set(e.value()),
                            }
                            label { "IPv4 CIDR" }
                            input {
                                required: true,
                                placeholder: "10.72.0.0/24",
                                value: "{net_cidr}",
                                oninput: move |e| net_cidr.set(e.value()),
                            }
                            label { "MTU" }
                            input {
                                r#type: "number",
                                min: "576",
                                max: "9000",
                                value: "{net_mtu}",
                                oninput: move |e| net_mtu.set(e.value()),
                            }
                        }
                        div { class: "options",
                            label { class: "choice",
                                input {
                                    r#type: "radio",
                                    name: "default_action",
                                    checked: net_action() == "allow",
                                    onchange: move |_| net_action.set("allow".to_owned()),
                                }
                                b { "Open mesh (allow)" }
                                span { "enrolled devices can reach each other unless denied by policy" }
                            }
                            label { class: "choice",
                                input {
                                    r#type: "radio",
                                    name: "default_action",
                                    checked: net_action() == "deny",
                                    onchange: move |_| net_action.set("deny".to_owned()),
                                }
                                b { "Zero-trust (deny)" }
                                span { "traffic blocked by default until allowed by ACL rule" }
                            }
                        }
                        div { class: "actions",
                            button { r#type: "submit", "Create managed mesh" }
                        }
                    }
                }
            }

            details { class: "reveal ghost",
                summary {
                    Icon { name: "plus".to_owned(), size: 15 }
                    "New P2P mesh"
                }
                div { class: "panel",
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let h = p2p_host().trim().to_owned();
                                let req = CreateP2pMeshReq {
                                    name: p2p_name(),
                                    cidr: p2p_cidr(),
                                    open: p2p_open(),
                                    hostname: if h.is_empty() { None } else { Some(h) },
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.create_p2p(&client, req).await {
                                        Ok(res) => {
                                            p2p_name.set(String::new());
                                            on_flash.call(Flash::success(res.message));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        div { class: "fields",
                            label { "mesh name" }
                            input {
                                required: true,
                                placeholder: "field-p2p",
                                value: "{p2p_name}",
                                oninput: move |e| p2p_name.set(e.value()),
                            }
                            label { "IPv4 CIDR" }
                            input {
                                required: true,
                                placeholder: "10.88.1.0/24",
                                value: "{p2p_cidr}",
                                oninput: move |e| p2p_cidr.set(e.value()),
                            }
                            label { "hostname" }
                            input {
                                placeholder: "hive",
                                value: "{p2p_host}",
                                oninput: move |e| p2p_host.set(e.value()),
                            }
                        }
                        div { class: "options",
                            label { class: "choice",
                                input {
                                    r#type: "radio",
                                    name: "p2p_open",
                                    checked: !p2p_open(),
                                    onchange: move |_| p2p_open.set(false),
                                }
                                b { "Coordinator approval" }
                                span { "invited peers wait in the approval queue before joining" }
                            }
                            label { class: "choice",
                                input {
                                    r#type: "radio",
                                    name: "p2p_open",
                                    checked: p2p_open(),
                                    onchange: move |_| p2p_open.set(true),
                                }
                                b { "Open join" }
                                span { "anyone with a valid invite code joins automatically" }
                            }
                        }
                        div { class: "actions",
                            button { r#type: "submit", "Create P2P mesh" }
                        }
                    }
                }
            }

            details { class: "reveal ghost",
                summary {
                    Icon { name: "pull".to_owned(), size: 15 }
                    "Join P2P"
                }
                div { class: "panel",
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let h = join_host().trim().to_owned();
                                let req = JoinP2pMeshReq {
                                    invite_code: join_code(),
                                    hostname: if h.is_empty() { None } else { Some(h) },
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.join_p2p(&client, req).await {
                                        Ok(res) => {
                                            join_code.set(String::new());
                                            on_flash.call(Flash::success(res.message));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        div { class: "fields",
                            label { "invite code" }
                            input {
                                required: true,
                                placeholder: "warp-inv1-...",
                                value: "{join_code}",
                                oninput: move |e| join_code.set(e.value()),
                            }
                            label { "hostname" }
                            input {
                                placeholder: "optional local name",
                                value: "{join_host}",
                                oninput: move |e| join_host.set(e.value()),
                            }
                        }
                        div { class: "actions",
                            button { r#type: "submit", "Join P2P mesh" }
                        }
                    }
                }
            }
        }

        div { class: "filter-pills",
            button {
                r#type: "button",
                class: if cur_mode == "all" { "fpill on" } else { "fpill" },
                onclick: move |_| mode.set("all".to_owned()),
                "All meshes " b { "{total_meshes}" }
            }
            button {
                r#type: "button",
                class: if cur_mode == "central" { "fpill on" } else { "fpill" },
                onclick: move |_| mode.set("central".to_owned()),
                "Central managed " b { "{central_count}" }
            }
            button {
                r#type: "button",
                class: if cur_mode == "p2p" { "fpill on" } else { "fpill" },
                onclick: move |_| mode.set("p2p".to_owned()),
                "Direct P2P " b { "{p2p_count}" }
            }
        }

        if managed_shown.is_empty() && p2p_shown.is_empty() {
            halo_plugin::kit::EmptyState {
                icon: "globe",
                title: if total_meshes == 0 { "No meshes yet" } else { "No matching meshes" },
                hint: if total_meshes == 0 { "Create a managed mesh or join a P2P mesh." } else { "Try another name, CIDR or mesh type." },
            }
        } else {
            div { class: "mesh-grid",
                for net in managed_shown {
                    {
                        let devs: Vec<_> = snap
                            .devices
                            .iter()
                            .filter(|d| d.network_id.as_deref() == Some(net.id.as_str()))
                            .collect();
                        let online = devs.iter().filter(|d| d.agent_connected).count();
                        let tunnels = snap
                            .tunnels
                            .iter()
                            .filter(|t| t.network_id == net.id && t.status == "active")
                            .count();
                        let routes = snap
                            .subnet_routes
                            .iter()
                            .filter(|r| r.network_id == net.id)
                            .count()
                            + snap
                                .hostname_routes
                                .iter()
                                .filter(|r| r.network_id == net.id)
                                .count();
                        let org_slug = snap
                            .organizations
                            .iter()
                            .find(|o| o.id == net.organization_id)
                            .map(|o| o.slug.as_str())
                            .unwrap_or(net.organization_id.as_str());
                        let cap = cidr_usable_hosts(&net.cidr);
                        let pct = ((devs.len() as u64) * 100)
                            .checked_div(cap)
                            .map(|raw| {
                                let min_pct = if devs.is_empty() { 0 } else { 3 };
                                raw.max(min_pct).min(100)
                            })
                            .unwrap_or(0);
                        let action_label = if net.default_action.is_empty() {
                            "allow".to_owned()
                        } else {
                            net.default_action.clone()
                        };
                        let action_tone = if action_label == "deny" {
                            StatusTone::Warn
                        } else {
                            StatusTone::Ok
                        };
                        let id_name = net.id.clone();
                        let id_inspect = net.id.clone();
                        let id_enroll = net.id.clone();
                        rsx! {
                            article { class: "mesh-card open-row",
                                div { class: "head",
                                    a {
                                        class: "name row-target",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            on_navigate.call(WarpRoute::ManagedMesh {
                                                id: id_name.clone(),
                                                tab: "devices".to_owned(),
                                            });
                                        },
                                        "{net.name}"
                                    }
                                    div { class: "badges",
                                        Badge { label: "central", tone: StatusTone::None }
                                        Badge { label: action_label, tone: action_tone }
                                    }
                                }
                                div { class: "meter", title: "{pct}% IPv4 used",
                                    i { style: "width: {pct}%;" }
                                }
                                div { class: "stats",
                                    span { small { "Devices" } b { "{online}/{devs.len()}" } }
                                    span { small { "Tunnels" } b { "{tunnels}" } }
                                    span { small { "Routes" } b { "{routes}" } }
                                }
                                div { class: "cidr-row",
                                    code { "{net.cidr}" }
                                    span { "MTU {net.mtu} · {org_slug} · v{net.version}" }
                                }
                                div { class: "card-actions",
                                    span { "{devs.len()}/{cap} IPv4 allocated" }
                                    div {
                                        button {
                                            r#type: "button",
                                            class: "small",
                                            onclick: move |_| {
                                                on_navigate.call(WarpRoute::ManagedMesh {
                                                    id: id_inspect.clone(),
                                                    tab: "devices".to_owned(),
                                                });
                                            },
                                            Icon { name: "overview".to_owned(), size: 14 }
                                            " Inspect"
                                        }
                                        button {
                                            r#type: "button",
                                            class: "ghost small",
                                            onclick: move |_| {
                                                on_navigate.call(WarpRoute::ManagedMesh {
                                                    id: id_enroll.clone(),
                                                    tab: "connect".to_owned(),
                                                });
                                            },
                                            Icon { name: "key".to_owned(), size: 14 }
                                            " Enroll"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                for mesh in p2p_shown {
                    {
                        let online = mesh.peers.iter().filter(|p| p.online).count();
                        let cap = cidr_usable_hosts(&mesh.cidr);
                        let pct = ((mesh.peers.len() as u64) * 100)
                            .checked_div(cap)
                            .map(|raw| {
                                let min_pct = if mesh.peers.is_empty() { 0 } else { 3 };
                                raw.max(min_pct).min(100)
                            })
                            .unwrap_or(0);
                        let name_link = mesh.name.clone();
                        let name_mgr = mesh.name.clone();
                        let name_inv = mesh.name.clone();
                        let local_ip = if mesh.local_ip.is_empty() { "—" } else { mesh.local_ip.as_str() };
                        rsx! {
                            article { class: "mesh-card open-row",
                                div { class: "head",
                                    a {
                                        class: "name row-target",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            on_navigate.call(WarpRoute::P2pMesh {
                                                name: name_link.clone(),
                                                tab: "peers".to_owned(),
                                            });
                                        },
                                        "{mesh.name}"
                                    }
                                    div { class: "badges",
                                        Badge { label: format!("p2p · {}", mesh.role), tone: StatusTone::Ok }
                                        if !mesh.pending_requests.is_empty() {
                                            Badge {
                                                label: format!("{} pending", mesh.pending_requests.len()),
                                                tone: StatusTone::Warn
                                            }
                                        }
                                    }
                                }
                                div { class: "meter p2p", title: "{pct}% IPv4 used",
                                    i { style: "width: {pct}%;" }
                                }
                                div { class: "stats",
                                    span { small { "Peers" } b { "{online}/{mesh.peers.len()}" } }
                                    span { small { "Invites" } b { "{mesh.invites.len()}" } }
                                    span { small { "Firewall" } b { "{mesh.firewall_rules.len()}" } }
                                }
                                div { class: "cidr-row",
                                    code { "{mesh.cidr}" }
                                    span { "local {local_ip}" }
                                }
                                div { class: "card-actions",
                                    span { if mesh.open_join { "open join" } else { "coordinator approval" } }
                                    div {
                                        button {
                                            r#type: "button",
                                            class: "small",
                                            onclick: move |_| {
                                                on_navigate.call(WarpRoute::P2pMesh {
                                                    name: name_mgr.clone(),
                                                    tab: "peers".to_owned(),
                                                });
                                            },
                                            Icon { name: "overview".to_owned(), size: 14 }
                                            " Manage"
                                        }
                                        button {
                                            r#type: "button",
                                            class: "ghost small",
                                            onclick: move |_| {
                                                on_navigate.call(WarpRoute::P2pMesh {
                                                    name: name_inv.clone(),
                                                    tab: "invites".to_owned(),
                                                });
                                            },
                                            Icon { name: "key".to_owned(), size: 14 }
                                            " Invite"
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
pub fn ManagedMeshWorkspace(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    net_id: String,
    tab: String,
    minted: Option<MintedWarpToken>,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let Some(net) = snap
        .networks
        .iter()
        .find(|n| n.id == net_id || n.name == net_id)
        .cloned()
    else {
        return rsx! {
            PageBand {
                title: "not found".to_owned(),
                icon: "globe".to_owned(),
                crumbs: vec![("root".to_owned(), "Meshes".to_owned())],
                on_crumb: Some(EventHandler::new(move |_| on_navigate.call(WarpRoute::Root))),
            }
            div { class: "card", p { "Managed network not found." } }
        };
    };

    let devs: Vec<_> = snap
        .devices
        .iter()
        .filter(|d| d.network_id.as_deref() == Some(net.id.as_str()))
        .cloned()
        .collect();
    let tokens: Vec<_> = snap
        .enrollment_tokens
        .iter()
        .filter(|t| t.network_id == net.id)
        .cloned()
        .collect();
    let tunnels: Vec<_> = snap
        .tunnels
        .iter()
        .filter(|t| t.network_id == net.id)
        .cloned()
        .collect();
    let serves: Vec<_> = snap
        .serves
        .iter()
        .filter(|s| s.network_id == net.id)
        .cloned()
        .collect();
    let sub_routes: Vec<_> = snap
        .subnet_routes
        .iter()
        .filter(|r| r.network_id == net.id)
        .cloned()
        .collect();
    let host_routes: Vec<_> = snap
        .hostname_routes
        .iter()
        .filter(|r| r.network_id == net.id)
        .cloned()
        .collect();
    let pols: Vec<_> = snap
        .policies
        .iter()
        .filter(|p| p.network_id.as_deref() == Some(net.id.as_str()) || p.network_id.is_none())
        .cloned()
        .collect();
    let org_slug = snap
        .organizations
        .iter()
        .find(|o| o.id == net.organization_id)
        .map(|o| o.slug.clone())
        .unwrap_or_else(|| net.organization_id.clone());

    let route_count = sub_routes.len() + host_routes.len();
    let tabs = vec![
        BandTab {
            id: "devices".to_owned(),
            label: "Devices".to_owned(),
            icon: "server".to_owned(),
            count: Some(devs.len().to_string()),
            tone: StatusTone::None,
            active: tab == "devices",
        },
        BandTab {
            id: "routes".to_owned(),
            label: "Routes".to_owned(),
            icon: "paths".to_owned(),
            count: Some(route_count.to_string()),
            tone: StatusTone::None,
            active: tab == "routes",
        },
        BandTab {
            id: "policies".to_owned(),
            label: "Access".to_owned(),
            icon: "private".to_owned(),
            count: Some(pols.len().to_string()),
            tone: StatusTone::None,
            active: tab == "policies",
        },
        BandTab {
            id: "connect".to_owned(),
            label: "Enroll".to_owned(),
            icon: "key".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: tab == "connect",
        },
        BandTab {
            id: "settings".to_owned(),
            label: "Settings".to_owned(),
            icon: "settings".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: tab == "settings",
        },
    ];

    let default_dev_id = devs
        .first()
        .or_else(|| snap.devices.first())
        .map(|d| d.endpoint_id.clone())
        .unwrap_or_default();

    let mut sub_ep = use_signal(move || default_dev_id.clone());
    let mut sub_cidr = use_signal(String::new);
    let mut sub_desc = use_signal(String::new);

    let default_dev_id2 = devs
        .first()
        .or_else(|| snap.devices.first())
        .map(|d| d.endpoint_id.clone())
        .unwrap_or_default();
    let mut host_ep = use_signal(move || default_dev_id2.clone());
    let mut host_name = use_signal(String::new);
    let mut host_ip = use_signal(String::new);
    let mut host_wildcard = use_signal(|| false);
    let mut host_desc = use_signal(String::new);

    let mut pol_name = use_signal(String::new);
    let mut pol_action = use_signal(|| "allow".to_owned());
    let mut pol_src = use_signal(String::new);
    let mut pol_dst = use_signal(String::new);
    let mut pol_proto = use_signal(|| "any".to_owned());
    let mut pol_ports = use_signal(|| "*".to_owned());
    let mut pol_prio = use_signal(|| "200".to_owned());

    let net_id_tab = net.id.clone();
    let def_action = if net.default_action.is_empty() {
        "allow".to_owned()
    } else {
        net.default_action.clone()
    };

    let dev_choices: Vec<_> = if devs.is_empty() {
        snap.devices.clone()
    } else {
        devs.clone()
    };

    let ctrl_url = if snap.ops.control_url.is_empty() {
        "https://warp.bresilla.com"
    } else {
        snap.ops.control_url.as_str()
    };
    let edge_dom = if snap.ops.edge_domain.is_empty() {
        "bresilla.app"
    } else {
        snap.ops.edge_domain.as_str()
    };

    rsx! {
        PageBand {
            title: net.name.clone(),
            icon: "globe".to_owned(),
            crumbs: vec![("root".to_owned(), "Meshes".to_owned())],
            summary: Some(rsx! {
                super::RefreshControls {}
                Badge { label: "central", tone: StatusTone::None }
                Badge {
                    label: def_action.clone(),
                    tone: if def_action == "deny" { StatusTone::Warn } else { StatusTone::Ok }
                }
                span { "{net.cidr} · MTU {net.mtu} · org {org_slug} · v{net.version}" }
            }),
            tabs,
            on_crumb: Some(EventHandler::new(move |_| on_navigate.call(WarpRoute::Root))),
            on_tab: Some(EventHandler::new(move |next_tab: String| {
                on_navigate.call(WarpRoute::ManagedMesh {
                    id: net_id_tab.clone(),
                    tab: next_tab,
                });
            })),
        }

        if let Some(m) = minted {
            IssuedBanner {
                minted: m,
                on_dismiss: move |_| store.write().last_minted = None,
            }
        }

        if tab == "devices" {
            {
                let cap_usable = cidr_usable_hosts(&net.cidr);
                let active_ips = devs
                    .iter()
                    .filter(|d| d.membership_status.as_deref() == Some("active") && d.expired_at.is_none())
                    .count() as u64;
                let pending_ips = devs
                    .iter()
                    .filter(|d| d.membership_status.as_deref() == Some("pending"))
                    .count() as u64;
                let expired_ips = devs
                    .iter()
                    .filter(|d| d.expired_at.is_some() || d.membership_status.as_deref() == Some("suspended"))
                    .count() as u64;
                let used_ips: Vec<String> = devs
                    .iter()
                    .filter_map(|d| d.assigned_ip.clone())
                    .collect();
                let allocated = active_ips + pending_ips + expired_ips;
                let free_ips = cap_usable.saturating_sub(allocated);
                let next_ip = next_free_ipv4(&net.cidr, &used_ips)
                    .unwrap_or_else(|| "exhausted".to_owned());
                let segments = vec![
                    BarSegment {
                        label: "Active".to_owned(),
                        value: active_ips as f64,
                        display: active_ips.to_string(),
                        color: "var(--ok)".to_owned(),
                    },
                    BarSegment {
                        label: "Pending".to_owned(),
                        value: pending_ips as f64,
                        display: pending_ips.to_string(),
                        color: "var(--warn)".to_owned(),
                    },
                    BarSegment {
                        label: "Expired/Susp".to_owned(),
                        value: expired_ips as f64,
                        display: expired_ips.to_string(),
                        color: "var(--bad)".to_owned(),
                    },
                    BarSegment {
                        label: "Reserved".to_owned(),
                        value: 2.0,
                        display: "2".to_owned(),
                        color: "var(--mute)".to_owned(),
                    },
                    BarSegment {
                        label: "Free".to_owned(),
                        value: free_ips as f64,
                        display: free_ips.to_string(),
                        color: "var(--line-strong)".to_owned(),
                    },
                ];
                rsx! {
                    section { class: "set",
                        h3 { "CIDR IPv4 Allocation · {net.cidr}" }
                        div {
                            SegmentedBar { segments, show_legend: true }
                            div { class: "inline-actions", style: "margin-top: var(--s2); font-size: var(--site-font-tiny);",
                                span { class: "mute", "Usable hosts: {cap_usable} · Allocated: {allocated}" }
                                span { class: "mute", "Next free IP:" }
                                code { "{next_ip}" }
                            }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Enrolled Devices ({devs.len()})" }
                div {
                    if devs.is_empty() {
                        div { class: "empty", "No devices enrolled in this mesh." }
                    } else {
                        table {
                            thead { tr { th { "device" } th { "addresses" } th { "status" } th { "path" } th { "tags" } th { "" } } }
                            tbody {
                                for d in &devs {
                                    {
                                        let (st_label, st_tone) = device_pill_info(d);
                                        let ep_link = d.endpoint_id.clone();
                                        let ep_insp = d.endpoint_id.clone();
                                        let ep_act = d.endpoint_id.clone();
                                        let ep_del = d.endpoint_id.clone();
                                        let is_active = d.membership_status.as_deref() == Some("active");
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        let dname = if d.name.is_empty() { short_id(&d.endpoint_id, 12) } else { d.name.clone() };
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
                                                    code { "{d.assigned_ip.as_deref().unwrap_or(\"—\")}" }
                                                    span { class: "sub", code { "{d.tenant_ipv6}" } }
                                                }
                                                td { Badge { label: st_label, tone: st_tone } }
                                                td { PathBadge { path: d.path.clone(), latency_ms: d.latency_ms } }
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
                                                                "Inspect"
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
                                                            ConfirmButton {
                                                                label: "Delete".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c2.clone();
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

            if !tunnels.is_empty() {
                section { class: "set",
                    h3 { "Public Tunnels ({tunnels.len()})" }
                    div {
                        table {
                            thead { tr { th { "hostname" } th { "port" } th { "protocol" } th { "status" } th { "" } } }
                            tbody {
                                for t in &tunnels {
                                    {
                                        let tid = t.id.clone();
                                        let tep = t.endpoint_id.clone();
                                        let c = transport.clone();
                                        let tone = match t.status.as_str() {
                                            "active" => StatusTone::Ok,
                                            "error" => StatusTone::Fail,
                                            _ => StatusTone::Warn,
                                        };
                                        rsx! {
                                            tr {
                                                td { a { class: "peer-link", href: "https://{t.public_hostname}", target: "_blank", rel: "noreferrer", "{t.public_hostname}" } }
                                                td { code { ":{t.local_port}" } }
                                                td { Badge { label: t.protocol.clone(), tone: StatusTone::None } }
                                                td { Badge { label: t.status.clone(), tone } }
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

            if !serves.is_empty() {
                section { class: "set",
                    h3 { "Private Mesh Serves ({serves.len()})" }
                    div {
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
        }

        if tab == "routes" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add subnet route"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let nid = net.id.clone();
                                let fb_ep = dev_choices.first().map(|d| d.endpoint_id.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let ep = if sub_ep().is_empty() { fb_ep.clone() } else { sub_ep() };
                                    let req = AddSubnetRouteReq {
                                        network_id: nid.clone(),
                                        endpoint_id: ep,
                                        cidr: sub_cidr(),
                                        description: sub_desc(),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_subnet_route(&client, req).await {
                                            Ok(r) => {
                                                sub_cidr.set(String::new());
                                                sub_desc.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "router device" }
                                select {
                                    value: "{sub_ep}",
                                    onchange: move |e| sub_ep.set(e.value()),
                                    for d in &dev_choices {
                                        option {
                                            value: "{d.endpoint_id}",
                                            "{d.name} ({d.assigned_ip.as_deref().unwrap_or(&short_id(&d.endpoint_id, 8))})"
                                        }
                                    }
                                }
                                label { "subnet CIDR" }
                                input {
                                    required: true,
                                    placeholder: "192.168.10.0/24",
                                    value: "{sub_cidr}",
                                    oninput: move |e| sub_cidr.set(e.value()),
                                }
                                label { "description" }
                                input {
                                    placeholder: "Office LAN",
                                    value: "{sub_desc}",
                                    oninput: move |e| sub_desc.set(e.value()),
                                }
                            }
                            div { class: "actions",
                                button { r#type: "submit", "Advertise subnet route" }
                            }
                        }
                    }
                }

                details { class: "reveal ghost",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add hostname route"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let nid = net.id.clone();
                                let fb_ep = dev_choices.first().map(|d| d.endpoint_id.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let ep = if host_ep().is_empty() { fb_ep.clone() } else { host_ep() };
                                    let req = AddHostnameRouteReq {
                                        network_id: nid.clone(),
                                        endpoint_id: ep,
                                        hostname: host_name(),
                                        target_ip: host_ip(),
                                        is_wildcard: host_wildcard(),
                                        description: host_desc(),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_hostname_route(&client, req).await {
                                            Ok(r) => {
                                                host_name.set(String::new());
                                                host_ip.set(String::new());
                                                host_wildcard.set(false);
                                                host_desc.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "target device" }
                                select {
                                    value: "{host_ep}",
                                    onchange: move |e| host_ep.set(e.value()),
                                    for d in &dev_choices {
                                        option {
                                            value: "{d.endpoint_id}",
                                            "{d.name} ({d.assigned_ip.as_deref().unwrap_or(&short_id(&d.endpoint_id, 8))})"
                                        }
                                    }
                                }
                                label { "DNS hostname" }
                                input {
                                    required: true,
                                    placeholder: "db.internal.warp or *.svc.warp",
                                    value: "{host_name}",
                                    oninput: move |e| host_name.set(e.value()),
                                }
                                label { "target IP" }
                                input {
                                    required: true,
                                    placeholder: "10.70.0.2",
                                    value: "{host_ip}",
                                    oninput: move |e| host_ip.set(e.value()),
                                }
                                label { "description" }
                                input {
                                    placeholder: "optional note",
                                    value: "{host_desc}",
                                    oninput: move |e| host_desc.set(e.value()),
                                }
                            }
                            div { class: "options",
                                label { class: "choice",
                                    input {
                                        r#type: "checkbox",
                                        checked: host_wildcard(),
                                        onchange: move |e| host_wildcard.set(e.checked()),
                                    }
                                    b { "Wildcard DNS (*.domain)" }
                                    span { "match all subdomains under this hostname" }
                                }
                            }
                            div { class: "actions",
                                button { r#type: "submit", "Add hostname route" }
                            }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Subnet Routes ({sub_routes.len()})" }
                div {
                    if sub_routes.is_empty() {
                        div { class: "empty", "No subnet routes advertised." }
                    } else {
                        table {
                            thead { tr { th { "cidr" } th { "router" } th { "description" } th { "state" } th { "" } } }
                            tbody {
                                for r in &sub_routes {
                                    {
                                        let rid = r.id.clone();
                                        let c = transport.clone();
                                        let router = snap
                                            .devices
                                            .iter()
                                            .find(|d| d.endpoint_id == r.endpoint_id)
                                            .map(|d| d.name.clone())
                                            .unwrap_or_else(|| short_id(&r.endpoint_id, 12));
                                        rsx! {
                                            tr {
                                                td { code { "{r.cidr}" } }
                                                td { "{router}" }
                                                td { if r.description.is_empty() { "—" } else { "{r.description}" } }
                                                td { Badge { label: if r.enabled { "enabled" } else { "disabled" }, tone: if r.enabled { StatusTone::Ok } else { StatusTone::None } } }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = rid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_subnet_route(&client, &id).await {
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

            section { class: "set",
                h3 { "Hostname / DNS Routes ({host_routes.len()})" }
                div {
                    if host_routes.is_empty() {
                        div { class: "empty", "No hostname routes configured." }
                    } else {
                        table {
                            thead { tr { th { "hostname" } th { "target ip" } th { "device" } th { "description" } th { "state" } th { "" } } }
                            tbody {
                                for r in &host_routes {
                                    {
                                        let rid = r.id.clone();
                                        let c = transport.clone();
                                        let dev_name = snap
                                            .devices
                                            .iter()
                                            .find(|d| d.endpoint_id == r.endpoint_id)
                                            .map(|d| d.name.clone())
                                            .unwrap_or_else(|| short_id(&r.endpoint_id, 12));
                                        rsx! {
                                            tr {
                                                td {
                                                    code { "{r.hostname}" }
                                                    if r.is_wildcard || r.hostname.starts_with("*.") {
                                                        " "
                                                        Badge { label: "wildcard", tone: StatusTone::Ok }
                                                    }
                                                }
                                                td { code { "{r.target_ip}" } }
                                                td { "{dev_name}" }
                                                td { if r.description.is_empty() { "—" } else { "{r.description}" } }
                                                td { Badge { label: if r.enabled { "enabled" } else { "disabled" }, tone: if r.enabled { StatusTone::Ok } else { StatusTone::None } } }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = rid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_hostname_route(&client, &id).await {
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

            {
                let exit_count = devs.iter().filter(|d| d.exit_node).count();
                rsx! {
                    section { class: "set",
                        h3 { "Exit Nodes ({exit_count}/{devs.len()})" }
                        div {
                            if devs.is_empty() {
                                div { class: "empty", "No devices in this network." }
                            } else {
                                table {
                                    thead { tr { th { "device" } th { "mesh ip" } th { "role" } th { "" } } }
                                    tbody {
                                        for d in &devs {
                                            {
                                                let ep_link = d.endpoint_id.clone();
                                                let ep_tog = d.endpoint_id.clone();
                                                let next_exit = !d.exit_node;
                                                let c = transport.clone();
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
                                                                "{d.name}"
                                                            }
                                                        }
                                                        td { code { "{d.assigned_ip.as_deref().unwrap_or(\"—\")}" } }
                                                        td { Badge { label: if d.exit_node { "exit node" } else { "standard" }, tone: if d.exit_node { StatusTone::Ok } else { StatusTone::None } } }
                                                        td { class: "num",
                                                            button {
                                                                r#type: "button",
                                                                class: if d.exit_node { "ghost small" } else { "small" },
                                                                onclick: move |_| {
                                                                    let client = c.clone();
                                                                    let ep = ep_tog.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.set_exit_node(&client, &ep, next_exit).await {
                                                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                if d.exit_node { "Disable" } else { "Enable exit node" }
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

        if tab == "policies" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add policy rule"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let oid = net.organization_id.clone();
                                let nid = net.id.clone();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let req = AddPolicyRuleReq {
                                        org: oid.clone(),
                                        network_id: Some(nid.clone()),
                                        name: pol_name(),
                                        action: pol_action(),
                                        src: pol_src(),
                                        dst: pol_dst(),
                                        protocol: pol_proto(),
                                        ports: pol_ports(),
                                        priority: pol_prio().parse().unwrap_or(200),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_policy(&client, req).await {
                                            Ok(r) => {
                                                pol_name.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "name" }
                                input { required: true, placeholder: "allow-web-to-db", value: "{pol_name}", oninput: move |e| pol_name.set(e.value()) }
                                label { "action" }
                                select { value: "{pol_action}", onchange: move |e| pol_action.set(e.value()),
                                    option { value: "allow", "allow" }
                                    option { value: "deny", "deny" }
                                }
                                label { "source" }
                                input { required: true, placeholder: "tag:server or group:infra or *", value: "{pol_src}", oninput: move |e| pol_src.set(e.value()) }
                                label { "destination" }
                                input { required: true, placeholder: "tag:storage or *", value: "{pol_dst}", oninput: move |e| pol_dst.set(e.value()) }
                                label { "protocol" }
                                select { value: "{pol_proto}", onchange: move |e| pol_proto.set(e.value()),
                                    option { value: "any", "any" }
                                    option { value: "tcp", "tcp" }
                                    option { value: "udp", "udp" }
                                    option { value: "icmp", "icmp" }
                                }
                                label { "ports" }
                                input { placeholder: "443,5432 or *", value: "{pol_ports}", oninput: move |e| pol_ports.set(e.value()) }
                                label { "priority" }
                                input { r#type: "number", min: "1", max: "9999", value: "{pol_prio}", oninput: move |e| pol_prio.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Add policy rule" } }
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "ghost",
                    onclick: move |_| {
                        on_navigate.call(WarpRoute::JumpTab {
                            tab: "posture".to_owned(),
                            sub: "simulator".to_owned(),
                        });
                    },
                    Icon { name: "play".to_owned(), size: 15 }
                    " Open Policy Simulator"
                }
            }

            section { class: "set",
                h3 { "Policy Rules ({pols.len()})" }
                div {
                    if pols.is_empty() {
                        div { class: "empty", "No ACL policy rules configured." }
                    } else {
                        table {
                            thead { tr { th { class: "num", "prio" } th { "rule" } th { "action" } th { "match" } th { "traffic" } th { "" } } }
                            tbody {
                                for p in &pols {
                                    {
                                        let pid = p.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { class: "num", "{p.priority}" }
                                                td {
                                                    b { "{p.name}" }
                                                    span { class: "sub", if p.network_id.is_some() { "network" } else { "org-wide" } }
                                                }
                                                td { Badge { label: p.action.clone(), tone: if p.action == "allow" { StatusTone::Ok } else { StatusTone::Fail } } }
                                                td { code { "{p.src}" } " → " code { "{p.dst}" } }
                                                td { code { "{p.protocol}" } " : " code { "{p.ports}" } }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = pid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_policy(&client, &id).await {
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

        if tab == "connect" {
            section { class: "set",
                h3 { "Quick-Enroll Wizard" }
                div {
                    QuickEnrollWizard {
                        transport: transport.clone(),
                        store,
                        snap: snap.clone(),
                        fixed_network_id: Some(net.id.clone()),
                        on_flash,
                    }
                }
            }

            section { class: "set",
                h3 { "Issued Tokens ({tokens.len()})" }
                div {
                    if tokens.is_empty() {
                        div { class: "empty", "No enrollment tokens issued for this network." }
                    } else {
                        table {
                            thead { tr { th { "hash" } th { "tags" } th { "expires" } th { "state" } th { "" } } }
                            tbody {
                                for t in &tokens {
                                    {
                                        let thash = t.token_hash.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { code { "{short_id(&t.token_hash, 16)}" } }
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

            {
                let expose_cmd = format!(
                    "# Private mesh serve\nwarp share 3000 --allow tag:admin\n\n# Public HTTPS via *.{edge_dom}\nwarp tunnel 8080 --subdomain app\n\n# Zero-trust SSH & file send\nwarp ssh hive\nwarp send ./archive.tar.zst nas"
                );
                rsx! {
                    section { class: "set",
                        h3 { "Declarative Config & Workflows" }
                        div {
                            div { class: "connect-grid",
                                AgentConfigGenerator {
                                    control_url: ctrl_url.to_owned(),
                                    serves: serves.clone(),
                                    dns_records: host_routes.clone(),
                                    subtitle: net.name.clone(),
                                }
                                div { class: "cmd-card",
                                    div { class: "ch", b { "Mesh Workflows" } span { class: "mute", "*.{edge_dom}" } }
                                    div { class: "cb",
                                        div { class: "cmd",
                                            CopyButton { text: expose_cmd.clone(), title: "Copy workflow commands".to_owned() }
                                            pre { "{expose_cmd}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if tab == "settings" {
            section { class: "set",
                h3 { "Network Configuration" }
                div {
                    dl { class: "kv",
                        dt { "Network ID" } dd { code { "{net.id}" } }
                        dt { "CIDR" } dd { code { "{net.cidr}" } }
                        dt { "MTU" } dd { "{net.mtu}" }
                        dt { "Default ACL" } dd { "{def_action}" }
                        dt { "ICMP Policy" } dd { "{net.icmp_policy.as_deref().unwrap_or(\"allow\")}" }
                        dt { "Created" } dd { "{fmt_when(Some(&net.created_at))}" }
                    }
                    div { class: "inline-actions", style: "margin-top: var(--s3);",
                        button {
                            r#type: "button",
                            class: "small",
                            onclick: {
                                let c = transport.clone();
                                let nid = net.id.clone();
                                move |_| {
                                    let client = c.clone();
                                    let id = nid.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.validate_network(&client, &id).await {
                                            Ok(res) => on_flash.call(Flash::success(format!(
                                                "Network validated (v{}, {} devices)",
                                                res.version, res.device_count
                                            ))),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            Icon { name: "check".to_owned(), size: 14 }
                            " Validate network"
                        }
                        if let Some(val) = store.read().last_network_validation.as_ref().filter(|v| v.network_id == net.id) {
                            Badge {
                                label: format!(
                                    "valid · v{} · {} devices",
                                    val.version,
                                    val.device_count
                                ),
                                tone: StatusTone::Ok
                            }
                        }
                    }
                }
            }

            section { class: "set danger",
                h3 { "Danger Zone" }
                div {
                    p { class: "mute", "Deleting this managed network revokes its enrollment tokens and removes active tunnels, serves, and routes." }
                    ConfirmButton {
                        label: format!("Delete {}", net.name),
                        class: "danger".to_owned(),
                        on_confirm: {
                            let c = transport.clone();
                            let nid = net.id.clone();
                            move |_| {
                                let client = c.clone();
                                let id = nid.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.delete_network(&client, &id).await {
                                        Ok(res) => {
                                            on_flash.call(Flash::success(res.message));
                                            on_navigate.call(WarpRoute::Root);
                                        }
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

#[component]
pub fn P2pMeshWorkspace(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    mesh_name: String,
    tab: String,
    minted: Option<MintedWarpToken>,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let Some(mesh) = snap
        .direct_meshes
        .iter()
        .find(|m| m.name == mesh_name || m.id == mesh_name)
        .cloned()
    else {
        return rsx! {
            PageBand {
                title: "not found".to_owned(),
                icon: "globe".to_owned(),
                crumbs: vec![("root".to_owned(), "Meshes".to_owned())],
                on_crumb: Some(EventHandler::new(move |_| on_navigate.call(WarpRoute::Root))),
            }
            div { class: "card", p { "Direct P2P mesh not found." } }
        };
    };

    let mut inv_exp = use_signal(|| "24h".to_owned());
    let mut inv_reuse = use_signal(|| true);
    let mut inv_approval = use_signal(|| true);

    let mut fw_dir = use_signal(|| "inbound".to_owned());
    let mut fw_action = use_signal(|| "allow".to_owned());
    let mut fw_proto = use_signal(|| "tcp".to_owned());
    let mut fw_ports = use_signal(|| "*".to_owned());
    let mut fw_peer = use_signal(|| "*".to_owned());

    let default_target = snap
        .networks
        .first()
        .map(|n| n.id.clone())
        .unwrap_or_default();
    let mut up_target = use_signal(move || default_target.clone());

    let tabs = vec![
        BandTab {
            id: "peers".to_owned(),
            label: "Peers".to_owned(),
            icon: "server".to_owned(),
            count: Some(mesh.peers.len().to_string()),
            tone: if mesh.pending_requests.is_empty() {
                StatusTone::None
            } else {
                StatusTone::Warn
            },
            active: tab == "peers",
        },
        BandTab {
            id: "invites".to_owned(),
            label: "Invites".to_owned(),
            icon: "key".to_owned(),
            count: Some(mesh.invites.len().to_string()),
            tone: StatusTone::None,
            active: tab == "invites",
        },
        BandTab {
            id: "firewall".to_owned(),
            label: "Firewall".to_owned(),
            icon: "private".to_owned(),
            count: Some(mesh.firewall_rules.len().to_string()),
            tone: StatusTone::None,
            active: tab == "firewall",
        },
        BandTab {
            id: "upgrade".to_owned(),
            label: "Graduate".to_owned(),
            icon: "push".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: tab == "upgrade",
        },
    ];

    let mname_tab = mesh.name.clone();
    let local_ip = if mesh.local_ip.is_empty() {
        "—"
    } else {
        mesh.local_ip.as_str()
    };
    let local_ep = short_id(
        if mesh.local_endpoint_id.is_empty() {
            "local"
        } else {
            &mesh.local_endpoint_id
        },
        16,
    );
    let join_lbl = if mesh.open_join {
        "open join"
    } else {
        "coordinator approval"
    };

    rsx! {
        PageBand {
            title: mesh.name.clone(),
            icon: "globe".to_owned(),
            crumbs: vec![("root".to_owned(), "Meshes".to_owned())],
            summary: Some(rsx! {
                super::RefreshControls {}
                Badge { label: format!("p2p · {}", mesh.role), tone: StatusTone::Ok }
                Badge { label: if mesh.data_plane_up { "up" } else { "down" }, tone: if mesh.data_plane_up { StatusTone::Ok } else { StatusTone::None } }
                span { "{mesh.cidr} · local {local_ip} · {join_lbl}" }
            }),
            tabs,
            on_crumb: Some(EventHandler::new(move |_| on_navigate.call(WarpRoute::Root))),
            on_tab: Some(EventHandler::new(move |next_tab: String| {
                on_navigate.call(WarpRoute::P2pMesh {
                    name: mname_tab.clone(),
                    tab: next_tab,
                });
            })),
        }

        if let Some(m) = minted {
            IssuedBanner {
                minted: m,
                on_dismiss: move |_| store.write().last_minted = None,
            }
        }

        if tab == "peers" {
            div { class: "cols",
                div {
                    if !mesh.pending_requests.is_empty() {
                        section { class: "set",
                            h3 { "Pending Join Requests ({mesh.pending_requests.len()})" }
                            div {
                                table {
                                    thead { tr { th { "hostname" } th { "peer id" } th { "requested" } th { "decision" } } }
                                    tbody {
                                        for r in &mesh.pending_requests {
                                            {
                                                let pid_a = r.peer_id.clone();
                                                let pid_d = r.peer_id.clone();
                                                let mn_a = mesh.name.clone();
                                                let mn_d = mesh.name.clone();
                                                let c1 = transport.clone();
                                                let c2 = transport.clone();
                                                rsx! {
                                                    tr {
                                                        td { b { "{r.hostname}" } }
                                                        td { code { "{short_id(&r.peer_id, 16)}" } }
                                                        td { class: "mute", "{fmt_when(Some(&r.requested_at))}" }
                                                        td {
                                                            div { class: "inline-actions",
                                                                button {
                                                                    r#type: "button",
                                                                    class: "small",
                                                                    onclick: move |_| {
                                                                        let client = c1.clone();
                                                                        let mn = mn_a.clone();
                                                                        let pid = pid_a.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.p2p_peer_action(&client, &mn, "accept", pid).await {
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
                                                                        let mn = mn_d.clone();
                                                                        let pid = pid_d.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.p2p_peer_action(&client, &mn, "deny", pid).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Deny"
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
                        h3 { "P2P Peers ({mesh.peers.len()})" }
                        div {
                            if mesh.peers.is_empty() {
                                div { class: "empty", "No peers connected yet." }
                            } else {
                                table {
                                    thead { tr { th { "peer" } th { "mesh ip" } th { "state" } th { "path" } th { "keep-alive" } th { "" } } }
                                    tbody {
                                        for p in &mesh.peers {
                                            {
                                                let pid = p.endpoint_id.clone();
                                                let mn = mesh.name.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    tr {
                                                        td {
                                                            b { "{p.hostname} " }
                                                            Badge { label: p.role.clone(), tone: if p.role == "coordinator" { StatusTone::Ok } else { StatusTone::None } }
                                                            span { class: "sub", code { "{short_id(&p.endpoint_id, 16)}" } }
                                                        }
                                                        td { code { "{p.ip}" } }
                                                        td { Badge { label: if p.online { "online" } else { "offline" }, tone: if p.online { StatusTone::Ok } else { StatusTone::None } } }
                                                        td { PathBadge { path: Some(p.path.clone()), latency_ms: p.latency_ms } }
                                                        td {
                                                            if p.keep_alive {
                                                                Badge { label: "keep-alive", tone: StatusTone::Ok }
                                                            } else {
                                                                span { class: "mute", "auto" }
                                                            }
                                                        }
                                                        td { class: "num",
                                                            if p.role != "coordinator" {
                                                                ConfirmButton {
                                                                    label: "Kick".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c.clone();
                                                                        let m = mn.clone();
                                                                        let peer = pid.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.p2p_peer_action(&client, &m, "kick", peer).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    }
                                                                }
                                                            } else {
                                                                span { class: "mute", "local" }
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

                div { class: "side",
                    div { class: "box",
                        div { class: "bh",
                            Icon { name: "server".to_owned(), size: 15 }
                            b { "Local Node" }
                        }
                        div { class: "bb",
                            dl { class: "kv",
                                dt { "Role" } dd { "{mesh.role}" }
                                dt { "CIDR" } dd { code { "{mesh.cidr}" } }
                                dt { "Local IP" } dd { code { "{local_ip}" } }
                                dt { "Endpoint" } dd { code { "{local_ep}" } }
                                dt { "Join policy" } dd { if mesh.open_join { "open" } else { "approval" } }
                            }
                        }
                    }
                }
            }
        }

        if tab == "invites" {
            section { class: "set",
                h3 { "Generate P2P Invite" }
                div {
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            let mn = mesh.name.clone();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let m = mn.clone();
                                let req = MintP2pInviteReq {
                                    expires: inv_exp(),
                                    reusable: inv_reuse(),
                                    require_approval: inv_approval(),
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.mint_p2p_invite(&client, &m, req).await {
                                        Ok(_) => on_flash.call(Flash::success("P2P invite generated")),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        div { class: "fields",
                            label { "validity" }
                            select { value: "{inv_exp}", onchange: move |e| inv_exp.set(e.value()),
                                option { value: "1h", "1 hour" }
                                option { value: "24h", "24 hours" }
                                option { value: "7d", "7 days" }
                            }
                        }
                        div { class: "options",
                            label { class: "choice",
                                input { r#type: "checkbox", checked: inv_reuse(), onchange: move |e| inv_reuse.set(e.checked()) }
                                b { "Reusable" }
                                span { "multiple peers can use this invite code" }
                            }
                            label { class: "choice",
                                input { r#type: "checkbox", checked: inv_approval(), onchange: move |e| inv_approval.set(e.checked()) }
                                b { "Require approval" }
                                span { "coordinator must accept each join request" }
                            }
                        }
                        div { class: "actions", button { r#type: "submit", "Generate P2P invite" } }
                    }
                }
            }

            section { class: "set",
                h3 { "Active Invites ({mesh.invites.len()})" }
                div {
                    if mesh.invites.is_empty() {
                        div { class: "empty", "No active invite codes yet." }
                    } else {
                        div { class: "connect-grid",
                            for inv in &mesh.invites {
                                {
                                    let cmd = format!("sudo warp join {}", inv.code);
                                    rsx! {
                                        div { class: "cmd-card",
                                            div { class: "ch",
                                                b { if inv.reusable { "Reusable invite" } else { "One-shot invite" } }
                                                span { class: "mute", "expires {fmt_when(Some(&inv.expires_at))}" }
                                            }
                                            div { class: "cb",
                                                div {
                                                    Badge {
                                                        label: if inv.require_approval { "approval required" } else { "instant join" },
                                                        tone: if inv.require_approval { StatusTone::Warn } else { StatusTone::Ok }
                                                    }
                                                }
                                                div { class: "cmd",
                                                    CopyButton { text: cmd.clone(), title: "Copy join command".to_owned() }
                                                    pre { "{cmd}" }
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

        if tab == "firewall" {
            details { class: "reveal",
                summary {
                    Icon { name: "plus".to_owned(), size: 15 }
                    "Add firewall rule"
                }
                div { class: "panel",
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            let mn = mesh.name.clone();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let m = mn.clone();
                                let req = AddP2pFirewallRuleReq {
                                    direction: fw_dir(),
                                    action: fw_action(),
                                    protocol: fw_proto(),
                                    ports: fw_ports(),
                                    peer: fw_peer(),
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.add_p2p_firewall(&client, &m, req).await {
                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        div { class: "fields",
                            label { "direction" }
                            select { value: "{fw_dir}", onchange: move |e| fw_dir.set(e.value()),
                                option { value: "inbound", "inbound" }
                                option { value: "outbound", "outbound" }
                            }
                            label { "action" }
                            select { value: "{fw_action}", onchange: move |e| fw_action.set(e.value()),
                                option { value: "allow", "allow" }
                                option { value: "deny", "deny" }
                            }
                            label { "protocol" }
                            select { value: "{fw_proto}", onchange: move |e| fw_proto.set(e.value()),
                                option { value: "tcp", "tcp" }
                                option { value: "udp", "udp" }
                                option { value: "icmp", "icmp" }
                                option { value: "any", "any" }
                            }
                            label { "ports" }
                            input { value: "{fw_ports}", oninput: move |e| fw_ports.set(e.value()) }
                            label { "peer" }
                            input { value: "{fw_peer}", oninput: move |e| fw_peer.set(e.value()) }
                        }
                        div { class: "actions", button { r#type: "submit", "Add firewall rule" } }
                    }
                }
            }

            section { class: "set",
                h3 { "P2P Firewall Rules ({mesh.firewall_rules.len()})" }
                div {
                    if mesh.firewall_rules.is_empty() {
                        div { class: "empty", "No firewall rules configured." }
                    } else {
                        table {
                            thead { tr { th { class: "num", "#" } th { "direction" } th { "action" } th { "protocol" } th { "ports" } th { "peer" } th { "" } } }
                            tbody {
                                for r in &mesh.firewall_rules {
                                    {
                                        let idx = r.index;
                                        let mn = mesh.name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { class: "num", "{r.index}" }
                                                td { "{r.direction}" }
                                                td { Badge { label: r.action.clone(), tone: if r.action == "allow" { StatusTone::Ok } else { StatusTone::Fail } } }
                                                td { code { "{r.protocol}" } }
                                                td { code { "{r.ports}" } }
                                                td { code { "{r.peer}" } }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Remove".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let m = mn.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.remove_p2p_firewall(&client, &m, idx).await {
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

        if tab == "upgrade" {
            section { class: "set",
                h3 { "Graduate to Central Control Plane" }
                div {
                    p { class: "mute",
                        "Convert this zero-server P2P mesh into a centrally managed Warp network on "
                        code { "{snap.ops.control_url}" }
                        " ("
                        code { "warp upgrade-to-managed" }
                        ")."
                    }
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            let mn = mesh.name.clone();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let m = mn.clone();
                                let target = up_target();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.upgrade_p2p(&client, &m, target).await {
                                        Ok(_) => {
                                            on_flash.call(Flash::success("Upgraded to Central Control Plane"));
                                            on_navigate.call(WarpRoute::Root);
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        div { class: "fields",
                            label { "target network" }
                            select { value: "{up_target}", onchange: move |e| up_target.set(e.value()),
                                for n in &snap.networks {
                                    option { value: "{n.id}", "{n.name} ({n.cidr})" }
                                }
                            }
                        }
                        div { class: "actions", button { r#type: "submit", "Upgrade to Central Control Plane" } }
                    }
                }
            }

            section { class: "set danger",
                h3 { "Danger Zone" }
                div {
                    p { class: "mute", "Leave " b { "{mesh.name}" } " and tear down its local P2P state." }
                    ConfirmButton {
                        label: format!("Leave {}", mesh.name),
                        class: "danger".to_owned(),
                        on_confirm: {
                            let c = transport.clone();
                            let mn = mesh.name.clone();
                            move |_| {
                                let client = c.clone();
                                let m = mn.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.leave_p2p(&client, &m).await {
                                        Ok(res) => {
                                            on_flash.call(Flash::success(res.message));
                                            on_navigate.call(WarpRoute::Root);
                                        }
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

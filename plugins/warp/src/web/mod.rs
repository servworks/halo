//! Dioxus web plugin for `warp` (meshes, devices, expose, edges, security, topology, admin).

mod devices;
mod edges;
mod expose;
mod meshes;
mod ops;
mod security;
mod topology;

use crate::protocol::{
    ADMINS_ONLY_MSG, HostnameRoute, MintEnrollTokenReq, MintedWarpToken, WarpDevice, WarpServe,
    WarpSnapshot, build_agent_json, build_nixos_agent_config, build_quick_enroll_script, fmt_when,
    short_id,
};
use crate::state::{LoadState, WarpStore};
use dioxus::prelude::*;
use halo_core::{PaletteItem, PaletteKind};
use halo_plugin::{
    kit::{
        Badge, CopyButton, LiveStatusPill, PageBand, ShortcutHint, SkeletonRows, SkeletonTiles,
        SshKeysPanel, StatusDot, set_palette_items, set_plugin_shortcuts,
    },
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

    fn nav_section<'a>(&self, tab: &'a str) -> &'a str {
        match tab.split(':').next().unwrap_or(tab) {
            "create-mesh" | "mesh" => "overview",
            "create-enroll" | "device" => "devices",
            "create-tunnel" => "tunnels",
            section => section,
        }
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

    fn create_tabs(&self, is_admin: bool) -> Vec<(String, String, String)> {
        if !is_admin {
            return Vec::new();
        }
        vec![
            (
                "create-enroll".to_owned(),
                "Enroll device".to_owned(),
                "key".to_owned(),
            ),
            (
                "create-tunnel".to_owned(),
                "Open tunnel".to_owned(),
                "broadcast".to_owned(),
            ),
            (
                "create-mesh".to_owned(),
                "New mesh".to_owned(),
                "globe".to_owned(),
            ),
        ]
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
pub fn QuickEnrollWizard(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    #[props(default)] fixed_network_id: Option<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let default_net = fixed_network_id
        .clone()
        .or_else(|| snap.networks.first().map(|n| n.id.clone()))
        .unwrap_or_default();
    let mut platform = use_signal(|| "nixos".to_owned());
    let mut net_id = use_signal(move || default_net.clone());
    let mut ttl_mins = use_signal(|| "60".to_owned());
    let mut tags = use_signal(String::new);
    let mut minted_tok = use_signal(|| Option::<String>::None);

    let ctrl_url = if snap.ops.control_url.is_empty() {
        "https://warp.bresilla.com".to_owned()
    } else {
        snap.ops.control_url.clone()
    };
    let tok_display = minted_tok().unwrap_or_else(|| "<ENROLL_TOKEN>".to_owned());
    let script = build_quick_enroll_script(&platform(), &ctrl_url, &tok_display);

    rsx! {
        div { class: "stack",
            div { class: "wizard-platforms",
                for (id, label) in [
                    ("nixos", "NixOS"),
                    ("linux", "Linux systemd"),
                    ("macos", "macOS"),
                    ("docker", "Docker"),
                ] {
                    {
                        let pid = id.to_owned();
                        let active = platform() == id;
                        rsx! {
                            button {
                                r#type: "button",
                                class: if active { "fpill on" } else { "fpill" },
                                onclick: move |_| platform.set(pid.clone()),
                                "{label}"
                            }
                        }
                    }
                }
            }
            form {
                class: "stack",
                onsubmit: {
                    let c = transport.clone();
                    let fixed = fixed_network_id.clone();
                    let fb_net = snap.networks.first().map(|n| n.id.clone()).unwrap_or_default();
                    move |ev: FormEvent| {
                        ev.prevent_default();
                        let client = c.clone();
                        let chosen = fixed
                            .clone()
                            .unwrap_or_else(|| if net_id().is_empty() { fb_net.clone() } else { net_id() });
                        let mins: u64 = ttl_mins().parse().unwrap_or(60).max(5);
                        let req = MintEnrollTokenReq {
                            organization_id: String::new(),
                            network_id: chosen,
                            tags: split_csv(&tags()),
                            ttl_seconds: mins * 60,
                        };
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.mint_enroll_token(&client, req).await {
                                Ok(m) => {
                                    minted_tok.set(Some(m.token.clone()));
                                    on_flash.call(Flash::success("Enrollment token minted for wizard"));
                                }
                                Err(e) => on_flash.call(Flash::error(e.message)),
                            }
                            store.set(st);
                        });
                    }
                },
                div { class: "fields",
                    if fixed_network_id.is_none() {
                        label { "network" }
                        select {
                            value: "{net_id}",
                            onchange: move |e| net_id.set(e.value()),
                            for n in &snap.networks {
                                option { value: "{n.id}", "{n.name} ({n.cidr})" }
                            }
                        }
                    }
                    label { "tags" }
                    input {
                        placeholder: "server,builder",
                        value: "{tags}",
                        oninput: move |e| tags.set(e.value()),
                    }
                    label { "TTL (minutes)" }
                    input {
                        r#type: "number",
                        min: "5",
                        max: "10080",
                        value: "{ttl_mins}",
                        oninput: move |e| ttl_mins.set(e.value()),
                    }
                }
                div { class: "actions",
                    button { r#type: "submit", "Mint token & generate command" }
                }
            }
            div { class: "cmd", style: "margin-top: var(--s3);",
                CopyButton { text: script.clone(), title: "Copy install & enroll script".to_owned() }
                pre { "{script}" }
            }
        }
    }
}

#[component]
pub fn AgentConfigGenerator(
    control_url: String,
    serves: Vec<WarpServe>,
    dns_records: Vec<HostnameRoute>,
    #[props(default = "agent".to_owned())] subtitle: String,
) -> Element {
    let mut mode = use_signal(|| "json".to_owned());
    let content = if mode() == "nixos" {
        build_nixos_agent_config(&control_url, &serves, &dns_records)
    } else {
        build_agent_json(&control_url, &serves, &dns_records)
    };
    let copy_title = if mode() == "nixos" {
        "Copy NixOS services.warp.agent".to_owned()
    } else {
        "Copy /etc/warp/agent.json".to_owned()
    };

    rsx! {
        div { class: "cmd-card",
            div { class: "ch",
                b { "Declarative Agent Config" }
                div { class: "inline-actions",
                    span { class: "mute", "{subtitle}" }
                    button {
                        r#type: "button",
                        class: if mode() == "json" { "fpill on" } else { "fpill" },
                        onclick: move |_| mode.set("json".to_owned()),
                        "agent.json"
                    }
                    button {
                        r#type: "button",
                        class: if mode() == "nixos" { "fpill on" } else { "fpill" },
                        onclick: move |_| mode.set("nixos".to_owned()),
                        "NixOS"
                    }
                }
            }
            div { class: "cb",
                div { class: "cmd",
                    CopyButton { text: content.clone(), title: copy_title }
                    pre { "{content}" }
                }
            }
        }
    }
}

fn sync_warp_palette(snap: &WarpSnapshot) {
    let mut items =
        Vec::with_capacity(snap.networks.len() + snap.devices.len() + snap.tunnels.len() + 2);
    for net in &snap.networks {
        items.push(PaletteItem {
            id: format!("warp-net:{}", net.id),
            label: format!("Mesh: {}", net.name),
            description: format!("{} · MTU {} · v{}", net.cidr, net.mtu, net.version),
            icon: "globe".to_owned(),
            kind: PaletteKind::Entity,
            target: format!("tab:mesh:{}", net.id),
            is_current: false,
        });
    }
    for dev in &snap.devices {
        let name = if dev.name.is_empty() {
            short_id(&dev.endpoint_id, 12)
        } else {
            dev.name.clone()
        };
        let ip = dev
            .assigned_ip
            .as_deref()
            .unwrap_or(dev.tenant_ipv6.as_str());
        let state = if dev.agent_connected {
            "online"
        } else {
            "offline"
        };
        items.push(PaletteItem {
            id: format!("warp-dev:{}", dev.endpoint_id),
            label: format!("Device: {name}"),
            description: format!("{ip} · {state}"),
            icon: "server".to_owned(),
            kind: PaletteKind::Entity,
            target: format!("tab:device:{}", dev.endpoint_id),
            is_current: false,
        });
    }
    for tun in &snap.tunnels {
        items.push(PaletteItem {
            id: format!("warp-tun:{}", tun.id),
            label: format!("Tunnel: {}", tun.public_hostname),
            description: format!(":{} · {} · {}", tun.local_port, tun.protocol, tun.status),
            icon: "public".to_owned(),
            kind: PaletteKind::Entity,
            target: "tab:tunnels".to_owned(),
            is_current: false,
        });
    }
    items.push(PaletteItem {
        id: "warp-act:enroll".to_owned(),
        label: "Quick Enroll Device".to_owned(),
        description: "Mint enrollment token with platform setup script".to_owned(),
        icon: "key".to_owned(),
        kind: PaletteKind::Action,
        target: "tab:create-enroll".to_owned(),
        is_current: false,
    });
    set_palette_items(items);
}

#[derive(Clone)]
struct LiveContext {
    store: Signal<WarpStore>,
    refresh_secs: Signal<u64>,
    previous: Signal<u64>,
    transport: BrowserTransport,
    on_flash: EventHandler<Flash>,
}

#[component]
fn RefreshControls() -> Element {
    let LiveContext {
        mut store,
        mut refresh_secs,
        mut previous,
        transport,
        on_flash,
    } = use_context();
    let mut busy = use_signal(|| false);
    let current = store.read();
    let Some(snap) = current.snapshot.data() else {
        return rsx! {};
    };
    let secs_now = refresh_secs();
    let live_label = match secs_now {
        0 => "Paused".to_owned(),
        s => format!("Live · {s}s"),
    };
    let ws_up = snap
        .ops
        .live_health
        .as_ref()
        .is_some_and(|h| h.ready || h.status == "ok");
    let ready_ok = snap.ops.readyz.status == "ready" || snap.ops.readyz.status == "ok";
    let live_tone = if secs_now == 0 {
        StatusTone::None
    } else if ws_up || ready_ok {
        StatusTone::Ok
    } else {
        StatusTone::Warn
    };

    let (label, tone) = if busy() {
        ("Refreshing…".to_owned(), StatusTone::None)
    } else if current.refresh_failed {
        ("Stale".to_owned(), StatusTone::Warn)
    } else {
        (live_label, live_tone)
    };
    rsx! {
        div { class: "live-bar",
            div { class: "seg", role: "group", aria_label: "Refresh interval",
                for secs in [5u64, 15] {
                    button {
                        r#type: "button",
                        class: if secs_now == secs { "on" } else { "" },
                        aria_pressed: secs_now == secs,
                        onclick: move |_| {
                            refresh_secs.set(secs);
                            previous.set(secs);
                        },
                        "{secs}s"
                    }
                }
            }
            LiveStatusPill {
                label,
                active: secs_now > 0,
                tone,
                on_toggle: move |_| {
                    let next = if refresh_secs() == 0 { previous() } else { 0 };
                    refresh_secs.set(next);
                },
                on_refresh: move |_| {
                    if busy() { return; }
                    busy.set(true);
                    let c = transport.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.refresh(&c).await;
                        if st.refresh_failed {
                            on_flash.call(Flash::warn("Refresh failed. Showing the last snapshot."));
                        } else if let Some(s) = st.snapshot.data() {
                            sync_warp_palette(s);
                            on_flash.call(Flash::info("Warp snapshot refreshed"));
                        }
                        store.with_mut(|current| {
                            current.snapshot = st.snapshot;
                            current.refresh_failed = st.refresh_failed;
                        });
                        busy.set(false);
                    });
                },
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
    let mut last_seq = use_signal(|| None);
    let mut local_tab_override = use_signal(|| Option::<(String, String)>::None);
    let refresh_secs = use_signal(|| 15u64);
    let previous = use_signal(|| 15u64);
    let mut poll_gen = use_signal(|| 0u64);

    use_context_provider(|| LiveContext {
        store,
        refresh_secs,
        previous,
        transport: transport.clone(),
        on_flash,
    });
    let is_admin = session
        .as_ref()
        .is_some_and(|s| s.is_admin || s.identity.is_admin_for("warp"));

    let resolve_tab_jump = |tab_str: &str| -> (WarpRoute, Option<(String, String)>) {
        if let Some(id) = tab_str.strip_prefix("mesh:") {
            (
                WarpRoute::ManagedMesh {
                    id: id.to_owned(),
                    tab: "devices".to_owned(),
                },
                None,
            )
        } else if let Some(id) = tab_str.strip_prefix("device:") {
            (WarpRoute::DeviceDetail { id: id.to_owned() }, None)
        } else if tab_str == "create-enroll" {
            (
                WarpRoute::Root,
                Some(("devices".to_owned(), "wizard".to_owned())),
            )
        } else if tab_str == "create-tunnel" {
            (
                WarpRoute::Root,
                Some(("tunnels".to_owned(), "create".to_owned())),
            )
        } else if tab_str == "create-mesh" {
            (
                WarpRoute::Root,
                Some(("overview".to_owned(), "create".to_owned())),
            )
        } else {
            (WarpRoute::Root, None)
        }
    };

    if Some(nav_seq) != last_seq() {
        last_seq.set(Some(nav_seq));
        let (next_route, next_override) = resolve_tab_jump(&active_tab);
        route.set(next_route);
        local_tab_override.set(next_override);
    }

    let t_init = transport.clone();
    use_effect(use_reactive((&is_admin,), move |(is_admin,)| {
        set_plugin_shortcuts(vec![
            ShortcutHint {
                keys: "Ctrl+K".to_owned(),
                label: "Jump to mesh, device, or tunnel".to_owned(),
            },
            ShortcutHint {
                keys: "1..7".to_owned(),
                label: "Switch Warp navigation tab".to_owned(),
            },
        ]);
        if is_admin && !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&c).await;
                if let Some(snap) = st.snapshot.data() {
                    sync_warp_palette(snap);
                }
                store.with_mut(|current| {
                    current.snapshot = st.snapshot;
                    current.refresh_failed = st.refresh_failed;
                });
            });
        }
    }));

    let t_poll = transport.clone();
    use_effect(use_reactive((&is_admin,), move |(is_admin,)| {
        let secs = refresh_secs();
        let generation = poll_gen.peek().wrapping_add(1);
        poll_gen.set(generation);
        if !is_admin || secs == 0 {
            return;
        }
        let c = t_poll.clone();
        spawn(async move {
            let ms = secs * 1000;
            loop {
                halo_plugin::kit::sleep_ms(ms as u32).await;
                if poll_gen() != generation {
                    break;
                }
                let mut st = store.read().clone();
                st.refresh(&c).await;
                if let Some(snap) = st.snapshot.data() {
                    sync_warp_palette(snap);
                }
                store.with_mut(|current| {
                    current.snapshot = st.snapshot;
                    current.refresh_failed = st.refresh_failed;
                });
            }
        });
    }));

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
            SkeletonTiles { count: 3 }
            SkeletonRows { count: 4 }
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
                            open_wizard: initial_sub.as_deref() == Some("wizard"),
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
                            open_create: initial_sub.as_deref() == Some("create"),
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

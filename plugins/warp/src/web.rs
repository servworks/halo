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
        vec![("sshkeys".to_owned(), "SSH Keys".to_owned())]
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
        "tunnels" => ("Expose & Tunnels", "globe"),
        "ssh" => ("SSH & Transfers", "key"),
        "posture" => ("Security & Tokens", "settings"),
        "audit" => ("Audit Log", "history"),
        "sshkeys" => ("SSH Keys", "key"),
        _ => ("Meshes", "globe"),
    };

    let band_summary = current.snapshot.data().map(|snap| {
        let nets = snap.stats.networks;
        let devs = snap.stats.devices_online;
        let total = snap.stats.devices_total;
        let domain = snap.ops.edge_domain.clone();
        rsx! { span { "{nets} central · {devs}/{total} online · {domain}" } }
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
                    let edge_pct = (snap.stats.edges_healthy * 100)
                        .checked_div(snap.stats.edges_total)
                        .unwrap_or(100);
                    let relay_pct = (snap.stats.relays_healthy * 100)
                        .checked_div(snap.stats.relays_total)
                        .unwrap_or(100);
                    let active_serves = snap.serves.iter().filter(|s| s.status == "active").count();
                    let active_ssh = snap.ssh_sessions.iter().filter(|s| s.status == "active").count();

                    rsx! {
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
                                span { class: "label", "Edges" }
                                span { class: "val", "{snap.stats.edges_healthy}/{snap.stats.edges_total}" }
                                div { class: "meter ok", i { style: "width: {edge_pct}%;" } }
                                span { class: "sub", "{snap.domains.len()} domains configured" }
                            }
                            div { class: "kpi",
                                span { class: "label", "Expose & Relays" }
                                span { class: "val",
                                    "{snap.stats.tunnels_active}"
                                    span { class: "sub", "tunnels · {active_serves} serves" }
                                }
                                div { class: "meter ok", i { style: "width: {relay_pct}%;" } }
                                span { class: "sub", "{snap.stats.relays_healthy}/{snap.stats.relays_total} relays · {active_ssh} SSH" }
                            }
                            div { class: "kpi",
                                span { class: "label", "Policies" }
                                span { class: "val", "{snap.stats.policies}" }
                                span { class: "sub", "{snap.stats.enrollment_tokens_active} active enroll tokens" }
                            }
                        }

                        if active_tab == "overview" && !snap.networks.is_empty() {
                            div { class: "mesh-grid",
                                for net in &snap.networks {
                                    {
                                        let net_devs: Vec<_> = snap.devices.iter().filter(|d| d.network_id.as_deref() == Some(net.id.as_str())).collect();
                                        let online = net_devs.iter().filter(|d| d.agent_connected).count();
                                        let total = net_devs.len();
                                        let pct = (online * 100).checked_div(total).unwrap_or(0);
                                        rsx! {
                                            div { class: "mesh-card",
                                                div { class: "head",
                                                    span { class: "name", "{net.name}" }
                                                    div { class: "badges",
                                                        Badge { label: "central", tone: StatusTone::None }
                                                        Badge { label: net.default_action.clone(), tone: if net.default_action == "deny" { StatusTone::Warn } else { StatusTone::Ok } }
                                                    }
                                                }
                                                div { class: "cidr-row",
                                                    span { "CIDR" }
                                                    code { "{net.cidr}" }
                                                    CopyButton { text: net.cidr.clone(), title: "Copy CIDR".to_owned() }
                                                }
                                                div { class: "stats",
                                                    span { small { "Online" } b { "{online}/{total}" } }
                                                    span { small { "MTU" } b { "{net.mtu}" } }
                                                    span { small { "Version" } b { "v{net.version}" } }
                                                }
                                                div { class: "meter", i { style: "width: {pct}%;" } }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if active_tab == "overview" || active_tab == "devices" {
                            div { class: "toolbar",
                                div { class: "joined",
                                    input {
                                        placeholder: "Search hostname, IP, or endpoint…",
                                        value: "{current.search_query}",
                                        oninput: move |e| store.write().search_query = e.value(),
                                    }
                                    select {
                                        value: "{current.device_filter}",
                                        onchange: move |e| store.write().device_filter = e.value(),
                                        option { value: "all", "all" }
                                        option { value: "online", "online" }
                                        option { value: "offline", "offline" }
                                    }
                                    button { r#type: "button", class: "ghost",
                                        Icon { name: "search".to_owned(), size: 15 }
                                        "Filter"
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
                                h3 { "Mesh devices" }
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
                            section { class: "set",
                                h3 { "Tunnels ({snap.tunnels.len()})" }
                                div {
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
                            section { class: "set",
                                h3 { "Mesh serves ({snap.serves.len()})" }
                                div {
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

                        if active_tab == "ssh" {
                            section { class: "set",
                                h3 { "SSH sessions ({snap.ssh_sessions.len()})" }
                                div {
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
                            if let Some(rec) = &current.active_recording {
                                section { class: "set",
                                    h3 { "Recording {rec.session_id} ({rec.format})" }
                                    div { pre { class: "logview", "{rec.content}" } }
                                }
                            }
                            section { class: "set",
                                h3 { "File transfers ({snap.transfers.len()})" }
                                div {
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

                        if active_tab == "audit" {
                            section { class: "set",
                                h3 { "Audit log ({snap.audit_logs.len()})" }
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

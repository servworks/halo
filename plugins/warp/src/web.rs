//! Dioxus web plugin for `warp` (mesh, live HMAC admin commands, tokens, posture & audit).

use crate::protocol::{
    KillSshReq, MintEnrollTokenReq, MintServiceTokenReq, PostureRecheckReq, StopServeReq,
    StopTunnelReq, TransferActionReq,
};
use crate::state::{LoadState, WarpStore};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, SshKeysPanel, StatGrid},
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

    rsx! {
        div { class: "pagehead",
            div {
                h1 { "warp" }
                div { class: "summary", "WireGuard mesh, live HMAC control commands, tunnels, SSH, posture & audit" }
            }
        }

        if active_tab == "sshkeys" {
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else {
            match &current.snapshot {
                LoadState::Idle | LoadState::Loading => rsx! { div { class: "card", "Loading warp mesh snapshot..." } },
                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                LoadState::Ready(snap) => rsx! {
                    StatGrid {
                        items: vec![
                            ("Devices".into(), format!("{}/{}", snap.stats.devices_online, snap.stats.devices_total)),
                            ("Edges".into(), format!("{}/{}", snap.stats.edges_healthy, snap.stats.edges_total)),
                            ("Relays".into(), format!("{}/{}", snap.stats.relays_healthy, snap.stats.relays_total)),
                            ("Tunnels".into(), format!("{}/{}", snap.stats.tunnels_active, snap.stats.tunnels_total)),
                        ]
                    }

                    if active_tab == "overview" || active_tab == "devices" {
                        section { class: "set",
                            h3 { "Mesh Devices" }
                            div { class: "body scroll",
                                div { class: "tb",
                                    input {
                                        placeholder: "Search hostname, IP, or endpoint...",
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
                                }
                                table {
                                    thead { tr { th { "Device" } th { "IP" } th { "Status" } th { "Posture" } } }
                                    tbody {
                                        for d in current.filtered_devices() {
                                            {
                                                let eid = d.endpoint_id.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    tr {
                                                        td { b { "{d.name}" } " " code { "{d.endpoint_id}" } }
                                                        td { code { "{d.assigned_ip.as_deref().unwrap_or(&d.tenant_ipv6)}" } }
                                                        td { Badge { label: if d.agent_connected { "online" } else { "offline" }, tone: if d.agent_connected { StatusTone::Ok } else { StatusTone::None } } }
                                                        td {
                                                            button {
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
                            div { class: "body scroll",
                                table {
                                    thead { tr { th { "Hostname" } th { "Proto" } th { "Port" } th { "Status" } th { "" } } }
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
                            h3 { "Mesh Serves ({snap.serves.len()})" }
                            div { class: "body scroll",
                                table {
                                    thead { tr { th { "Internal Host" } th { "Port" } th { "Status" } th { "" } } }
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
                            h3 { "SSH Sessions ({snap.ssh_sessions.len()})" }
                            div { class: "body scroll",
                                table {
                                    thead { tr { th { "Session" } th { "Target User" } th { "Status" } th { "Actions" } } }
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
                                                        td { class: "row",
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
                                if let Some(rec) = &current.active_recording {
                                    h2 { "Recording {rec.session_id} ({rec.format})" }
                                    pre { class: "logview", "{rec.content}" }
                                }
                            }
                        }
                        section { class: "set",
                            h3 { "File Transfers ({snap.transfers.len()})" }
                            div { class: "body scroll",
                                table {
                                    thead { tr { th { "File" } th { "Size" } th { "Status" } th { "Actions" } } }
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
                                                        td { class: "row",
                                                            if tr_item.status == "pending" {
                                                                button {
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

                    if active_tab == "posture" {
                        section { class: "set",
                            h3 { "Mint Enrollment Token vs Service/PQ Token" }
                            div { class: "body",
                                div { class: "tb",
                                    input { placeholder: "org-id", value: "{enroll_org}", oninput: move |e| enroll_org.set(e.value()) }
                                    input { placeholder: "network-id", value: "{enroll_net}", oninput: move |e| enroll_net.set(e.value()) }
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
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
                                                "Mint Enroll Token"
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
                                                "Mint Token"
                                            }
                                        }
                                    }
                                }
                                if let Some(minted) = &current.last_minted {
                                    div { class: "flash ok",
                                        span { b { "{minted.kind}: " } code { "{minted.token}" } }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "audit" {
                        section { class: "set",
                            h3 {
                                span { "Audit Log ({snap.audit_logs.len()})" }
                                {
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            class: "ghost small",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.verify_audit(&client).await {
                                                        Ok(v) => on_flash.call(if v.ok { Flash::success(v.message) } else { Flash::error(v.message) }),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "Verify Hash Chain"
                                        }
                                    }
                                }
                            }
                            div { class: "body scroll",
                                table {
                                    thead { tr { th { "#" } th { "Time" } th { "Actor" } th { "Action" } th { "Outcome" } } }
                                    tbody {
                                        for row in &snap.audit_logs {
                                            tr {
                                                td { class: "num", "{row.sequence}" }
                                                td { class: "mute", "{row.time}" }
                                                td { "{row.actor}" }
                                                td { code { "{row.action}" } }
                                                td { Badge { label: row.outcome.clone(), tone: if row.outcome == "ok" { StatusTone::Ok } else { StatusTone::Fail } } }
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

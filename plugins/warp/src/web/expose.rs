//! Expose page: Tunnels & Proxy Rules, Private Serves, SSH Sessions & Policies, Transfers & Send Consent.

use super::{IssuedBanner, WarpRoute, split_csv, transfer_tone};
use crate::protocol::{
    AddSshPolicyReq, AddTunnelRuleReq, CreateServeReq, CreateTunnelReq, KillSshReq,
    MintedWarpToken, StopServeReq, StopTunnelReq, TransferActionReq, WarpSnapshot, fmt_when,
    format_cast_time, parse_asciicast_v2, short_id,
};
use crate::state::WarpStore;
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, CopyButton, Icon, PageBand, UsageBar},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone, routes::encode_segment};
use std::collections::BTreeMap;

#[component]
pub fn ExposeView(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    initial_tab: String,
    minted: Option<MintedWarpToken>,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let open_create = initial_tab == "create";
    let mut tab = use_signal(|| "tunnels".to_owned());
    use_effect(use_reactive((&initial_tab,), move |(target,)| {
        tab.set(match target.as_str() {
            "" | "create" => "tunnels".to_owned(),
            _ => target,
        });
    }));

    let enrolled_devs: Vec<_> = snap
        .devices
        .iter()
        .filter(|d| d.network_id.is_some())
        .cloned()
        .collect();
    let default_dev = enrolled_devs
        .first()
        .or_else(|| snap.devices.first())
        .map(|d| d.endpoint_id.clone())
        .unwrap_or_default();
    let default_tun = snap
        .tunnels
        .first()
        .map(|t| t.id.clone())
        .unwrap_or_default();
    let default_org = snap
        .organizations
        .first()
        .map(|o| o.slug.clone())
        .unwrap_or_default();

    // Create tunnel form
    let mut tun_ep = use_signal(move || default_dev.clone());
    let mut tun_port = use_signal(|| "8080".to_owned());
    let mut tun_proto = use_signal(|| "https".to_owned());
    let mut tun_sub = use_signal(String::new);
    let mut tun_edge = use_signal(String::new);
    let mut tun_auth = use_signal(String::new);
    let mut tun_ttl = use_signal(String::new);

    // Add proxy rule form
    let mut rule_tun = use_signal(move || default_tun.clone());
    let mut rule_kind = use_signal(|| "path".to_owned());
    let mut rule_match = use_signal(String::new);
    let mut rule_port = use_signal(|| "8081".to_owned());
    let mut rule_target_ep = use_signal(String::new);
    let mut rule_strip = use_signal(|| false);

    // Expandable drawers and transcript viewer
    let mut expanded_tunnel = use_signal(|| Option::<String>::None);
    let mut expanded_serve = use_signal(|| Option::<String>::None);
    let mut cast_search = use_signal(String::new);
    let mut cast_raw = use_signal(|| false);

    // Create serve form
    let default_dev2 = enrolled_devs
        .first()
        .or_else(|| snap.devices.first())
        .map(|d| d.endpoint_id.clone())
        .unwrap_or_default();
    let mut srv_ep = use_signal(move || default_dev2.clone());
    let mut srv_port = use_signal(|| "3000".to_owned());
    let mut srv_proto = use_signal(|| "https".to_owned());
    let mut srv_host = use_signal(String::new);
    let mut srv_access = use_signal(|| "tags".to_owned());
    let mut srv_tags = use_signal(String::new);

    // Add SSH policy form
    let mut ssh_org = use_signal(move || default_org.clone());
    let mut ssh_name = use_signal(String::new);
    let mut ssh_src = use_signal(|| "tag:admin".to_owned());
    let mut ssh_dst = use_signal(|| "tag:server".to_owned());
    let mut ssh_users = use_signal(|| "root,bresilla".to_owned());
    let mut ssh_action = use_signal(|| "allow".to_owned());
    let mut ssh_record = use_signal(|| true);
    let mut ssh_check_secs = use_signal(String::new);
    let mut ssh_recorder = use_signal(String::new);
    let mut ssh_enforce_rec = use_signal(|| false);

    // Per-device send consent draft map
    let mut consent_drafts = use_signal(BTreeMap::<String, String>::new);

    let pending_xfer = snap
        .transfers
        .iter()
        .filter(|t| t.status == "pending")
        .count();
    let active_ssh = snap
        .ssh_sessions
        .iter()
        .filter(|s| s.status == "active")
        .count();

    let cur_tab = tab();
    let tabs = vec![
        BandTab {
            id: "tunnels".to_owned(),
            label: "Tunnels & Proxy".to_owned(),
            icon: "public".to_owned(),
            count: Some(snap.tunnels.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "tunnels",
        },
        BandTab {
            id: "serves".to_owned(),
            label: "Private Serves".to_owned(),
            icon: "private".to_owned(),
            count: Some(snap.serves.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "serves",
        },
        BandTab {
            id: "ssh".to_owned(),
            label: "SSH".to_owned(),
            icon: "code".to_owned(),
            count: Some(active_ssh.to_string()),
            tone: StatusTone::None,
            active: cur_tab == "ssh",
        },
        BandTab {
            id: "transfers".to_owned(),
            label: "Transfers".to_owned(),
            icon: "push".to_owned(),
            count: Some(snap.transfers.len().to_string()),
            tone: if pending_xfer > 0 {
                StatusTone::Warn
            } else {
                StatusTone::None
            },
            active: cur_tab == "transfers",
        },
    ];

    let active_rec = store.read().active_recording.clone();
    let dev_choices: Vec<_> = if enrolled_devs.is_empty() {
        snap.devices.clone()
    } else {
        enrolled_devs
    };

    rsx! {
        PageBand {
            title: "Expose".to_owned(),
            icon: "public".to_owned(),
            summary: Some(rsx! {
                super::RefreshControls {}
                span { "{snap.stats.tunnels_active} public tunnels · {snap.tunnel_rules.len()} proxy rules · {snap.serves.len()} serves · {active_ssh} SSH · {snap.transfers.len()} transfers" }
            }),
            tabs,
            on_tab: Some(EventHandler::new(move |next: String| tab.set(next))),
        }

        if let Some(m) = minted {
            IssuedBanner {
                minted: m,
                on_dismiss: move |_| store.write().last_minted = None,
            }
        }

        if cur_tab == "tunnels" {
            div { class: "toolbar",
                details { class: "reveal", open: open_create,
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Open public tunnel"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_ep = dev_choices.first().map(|d| d.endpoint_id.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let ep = if tun_ep().is_empty() { fb_ep.clone() } else { tun_ep() };
                                    let edge_val = tun_edge().trim().to_owned();
                                    let auth_val = tun_auth().trim().to_owned();
                                    let ttl_val = tun_ttl().trim().to_owned();
                                    let req = CreateTunnelReq {
                                        endpoint_id: ep,
                                        local_port: tun_port().parse().unwrap_or(8080),
                                        protocol: tun_proto(),
                                        subdomain: tun_sub(),
                                        edge_id: if edge_val.is_empty() { None } else { Some(edge_val) },
                                        basic_auth_user: if auth_val.is_empty() { None } else { Some(auth_val) },
                                        ttl: if ttl_val.is_empty() { None } else { Some(ttl_val) },
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_tunnel(&client, req).await {
                                            Ok(r) => {
                                                tun_sub.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "device" }
                                select { value: "{tun_ep}", onchange: move |e| tun_ep.set(e.value()),
                                    for d in &dev_choices {
                                        option { value: "{d.endpoint_id}", "{d.name} ({d.assigned_ip.as_deref().unwrap_or(&short_id(&d.endpoint_id, 8))})" }
                                    }
                                }
                                label { "local port" }
                                input { r#type: "number", min: "1", max: "65535", required: true, value: "{tun_port}", oninput: move |e| tun_port.set(e.value()) }
                                label { "protocol" }
                                select { value: "{tun_proto}", onchange: move |e| tun_proto.set(e.value()),
                                    option { value: "https", "https" }
                                    option { value: "tcp", "tcp" }
                                }
                                label { "subdomain" }
                                input { required: true, placeholder: "staging", value: "{tun_sub}", oninput: move |e| tun_sub.set(e.value()) }
                                label { "public edge" }
                                select { value: "{tun_edge}", onchange: move |e| tun_edge.set(e.value()),
                                    option { value: "", "Auto-select healthy edge" }
                                    for ed in &snap.edges {
                                        option { value: "{ed.id}", "{ed.name} (*.{ed.domain})" }
                                    }
                                }
                                label { "basic auth user" }
                                input { placeholder: "optional (e.g. dev)", value: "{tun_auth}", oninput: move |e| tun_auth.set(e.value()) }
                                label { "TTL" }
                                select { value: "{tun_ttl}", onchange: move |e| tun_ttl.set(e.value()),
                                    option { value: "", "No expiry" }
                                    option { value: "1h", "1 hour" }
                                    option { value: "24h", "24 hours" }
                                    option { value: "7d", "7 days" }
                                }
                            }
                            div { class: "actions", button { r#type: "submit", "Open public tunnel" } }
                        }
                    }
                }

                if !snap.tunnels.is_empty() {
                    details { class: "reveal ghost",
                        summary {
                            Icon { name: "paths".to_owned(), size: 15 }
                            "Add proxy rule"
                        }
                        div { class: "panel",
                            form {
                                class: "stack",
                                onsubmit: {
                                    let c = transport.clone();
                                    let fb_tun = snap.tunnels.first().map(|t| t.id.clone()).unwrap_or_default();
                                    move |ev: FormEvent| {
                                        ev.prevent_default();
                                        let client = c.clone();
                                        let tid = if rule_tun().is_empty() { fb_tun.clone() } else { rule_tun() };
                                        let target_ep_val = rule_target_ep().trim().to_owned();
                                        let req = AddTunnelRuleReq {
                                            tunnel_id: tid,
                                            kind: rule_kind(),
                                            match_pattern: rule_match(),
                                            target_port: rule_port().parse().unwrap_or(8081),
                                            target_endpoint_id: if target_ep_val.is_empty() { None } else { Some(target_ep_val) },
                                            strip_prefix: rule_strip(),
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.add_tunnel_rule(&client, req).await {
                                                Ok(r) => {
                                                    rule_match.set(String::new());
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    }
                                },
                                div { class: "fields",
                                    label { "tunnel" }
                                    select { value: "{rule_tun}", onchange: move |e| rule_tun.set(e.value()),
                                        for t in &snap.tunnels {
                                            option { value: "{t.id}", "{t.public_hostname} (:{t.local_port})" }
                                        }
                                    }
                                    label { "match kind" }
                                    select { value: "{rule_kind}", onchange: move |e| rule_kind.set(e.value()),
                                        option { value: "path", "path prefix" }
                                        option { value: "port", "port" }
                                    }
                                    label { "pattern" }
                                    input { required: true, placeholder: "/api/* or :8443", value: "{rule_match}", oninput: move |e| rule_match.set(e.value()) }
                                    label { "target port" }
                                    input { r#type: "number", min: "1", max: "65535", required: true, value: "{rule_port}", oninput: move |e| rule_port.set(e.value()) }
                                    label { "target device" }
                                    select { value: "{rule_target_ep}", onchange: move |e| rule_target_ep.set(e.value()),
                                        option { value: "", "Tunnel's own device" }
                                        for d in &dev_choices {
                                            option { value: "{d.endpoint_id}", "{d.name}" }
                                        }
                                    }
                                }
                                div { class: "options",
                                    label { class: "choice",
                                        input { r#type: "checkbox", checked: rule_strip(), onchange: move |e| rule_strip.set(e.checked()) }
                                        b { "Strip matched prefix" }
                                        span { "forward path without the matched prefix to backend port" }
                                    }
                                }
                                div { class: "actions", button { r#type: "submit", "Add proxy routing rule" } }
                            }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Public Tunnels ({snap.tunnels.len()})" }
                div {
                    if snap.tunnels.is_empty() {
                        div { class: "empty", "No public tunnels configured." }
                    } else {
                        table {
                            thead { tr { th { "public url" } th { "target" } th { "protocol" } th { "status" } th { "expires" } th { "edge" } th { "" } } }
                            tbody {
                                for t in &snap.tunnels {
                                    {
                                        let dev = snap.devices.iter().find(|d| d.endpoint_id == t.endpoint_id);
                                        let edge = t.edge_id.as_deref().and_then(|eid| snap.edges.iter().find(|ed| ed.id == eid));
                                        let tid = t.id.clone();
                                        let tid_exp = t.id.clone();
                                        let tep = t.endpoint_id.clone();
                                        let c = transport.clone();
                                        let logs: Vec<_> = snap
                                            .tunnel_request_logs
                                            .iter()
                                            .filter(|l| l.tunnel_id == t.id)
                                            .take(25)
                                            .cloned()
                                            .collect();
                                        let is_open = expanded_tunnel().as_deref() == Some(t.id.as_str());
                                        let tone = match t.status.as_str() {
                                            "active" => StatusTone::Ok,
                                            "error" => StatusTone::Fail,
                                            _ => StatusTone::Warn,
                                        };
                                        let dev_link = dev.map(|d| (d.endpoint_id.clone(), d.name.clone()));
                                        rsx! {
                                            tr {
                                                td {
                                                    a { class: "peer-link", href: "https://{t.public_hostname}", target: "_blank", rel: "noreferrer", "{t.public_hostname}" }
                                                    if let Some(u) = &t.basic_auth_user {
                                                        span { class: "sub", "basic auth: " code { "{u}" } }
                                                    }
                                                    if let Some(err) = &t.error_message {
                                                        span { class: "sub", Badge { label: err.clone(), tone: StatusTone::Fail } }
                                                    }
                                                }
                                                td {
                                                    if let Some((ep, dname)) = dev_link {
                                                        a {
                                                            class: "peer-link",
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                on_navigate.call(WarpRoute::DeviceDetail { id: ep.clone() });
                                                            },
                                                            "{dname}"
                                                        }
                                                        code { ":{t.local_port}" }
                                                    } else {
                                                        code { "{short_id(&t.endpoint_id, 12)}:{t.local_port}" }
                                                    }
                                                }
                                                td { Badge { label: t.protocol.clone(), tone: StatusTone::None } }
                                                td { Badge { label: t.status.clone(), tone } }
                                                td { class: "mute", "{fmt_when(t.expires_at.as_deref())}" }
                                                td {
                                                    if let Some(ed) = edge {
                                                        "{ed.name}"
                                                    } else {
                                                        span { class: "mute", "—" }
                                                    }
                                                }
                                                td { class: "num",
                                                    div { class: "inline-actions",
                                                        button {
                                                            r#type: "button",
                                                            class: "ghost small",
                                                            onclick: move |_| {
                                                                if is_open {
                                                                    expanded_tunnel.set(None);
                                                                } else {
                                                                    expanded_tunnel.set(Some(tid_exp.clone()));
                                                                }
                                                            },
                                                            if is_open { "Hide traffic" } else { "Traffic ({logs.len()})" }
                                                        }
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
                                            if is_open {
                                                tr { class: "drawer-row",
                                                    td { colspan: "7",
                                                        if logs.is_empty() {
                                                            span { class: "mute", "No HTTP traffic logs recorded for this tunnel yet." }
                                                        } else {
                                                            table {
                                                                thead { tr { th { "method" } th { "path" } th { "status" } th { class: "num", "latency" } th { "source ip" } th { "when" } } }
                                                                tbody {
                                                                    for l in &logs {
                                                                        {
                                                                            let st_tone = if l.status_code < 400 {
                                                                                StatusTone::Ok
                                                                            } else if l.status_code < 500 {
                                                                                StatusTone::Warn
                                                                            } else {
                                                                                StatusTone::Fail
                                                                            };
                                                                            rsx! {
                                                                                tr {
                                                                                    td { code { "{l.method}" } }
                                                                                    td { code { "{l.path}" } }
                                                                                    td { Badge { label: l.status_code.to_string(), tone: st_tone } }
                                                                                    td { class: "num", "{l.latency_ms} ms" }
                                                                                    td { code { "{l.source_ip.as_deref().unwrap_or(\"—\")}" } }
                                                                                    td { class: "mute", "{fmt_when(Some(&l.created_at))}" }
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
            }

            section { class: "set",
                h3 { "Proxy Routing Rules ({snap.tunnel_rules.len()})" }
                div {
                    if snap.tunnel_rules.is_empty() {
                        div { class: "empty", "No proxy routing rules configured." }
                    } else {
                        table {
                            thead { tr { th { class: "num", "prio" } th { "tunnel" } th { "kind" } th { "route" } th { "rewrite" } th { "" } } }
                            tbody {
                                for r in &snap.tunnel_rules {
                                    {
                                        let tun = snap.tunnels.iter().find(|t| t.id == r.tunnel_id);
                                        let rid = r.id.clone();
                                        let c = transport.clone();
                                        let tname = tun
                                            .map(|t| t.public_hostname.clone())
                                            .unwrap_or_else(|| short_id(&r.tunnel_id, 12));
                                        let tgt_dev = r.target_endpoint_id.as_deref().map(|ep| {
                                            snap.devices
                                                .iter()
                                                .find(|d| d.endpoint_id == ep)
                                                .map(|d| d.name.clone())
                                                .unwrap_or_else(|| short_id(ep, 10))
                                        });
                                        rsx! {
                                            tr {
                                                td { class: "num", "{r.priority}" }
                                                td { code { "{tname}" } }
                                                td { Badge { label: r.kind.clone(), tone: StatusTone::None } }
                                                td {
                                                    code { "{r.match_pattern}" }
                                                    " → "
                                                    if let Some(dn) = tgt_dev {
                                                        code { "{dn}:{r.target_port}" }
                                                    } else {
                                                        code { ":{r.target_port}" }
                                                    }
                                                }
                                                td {
                                                    if r.strip_prefix {
                                                        Badge { label: "strip prefix", tone: StatusTone::Warn }
                                                    } else {
                                                        span { class: "mute", "keep path" }
                                                    }
                                                }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = rid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_tunnel_rule(&client, &id).await {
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

        if cur_tab == "serves" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Share private service"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_ep = dev_choices.first().map(|d| d.endpoint_id.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let ep = if srv_ep().is_empty() { fb_ep.clone() } else { srv_ep() };
                                    let req = CreateServeReq {
                                        endpoint_id: ep,
                                        local_port: srv_port().parse().unwrap_or(3000),
                                        protocol: srv_proto(),
                                        internal_hostname: srv_host(),
                                        access_mode: srv_access(),
                                        allowed_tags: split_csv(&srv_tags()),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_serve(&client, req).await {
                                            Ok(r) => {
                                                srv_host.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "device" }
                                select { value: "{srv_ep}", onchange: move |e| srv_ep.set(e.value()),
                                    for d in &dev_choices {
                                        option { value: "{d.endpoint_id}", "{d.name} ({d.assigned_ip.as_deref().unwrap_or(&short_id(&d.endpoint_id, 8))})" }
                                    }
                                }
                                label { "local port" }
                                input { r#type: "number", min: "1", max: "65535", required: true, value: "{srv_port}", oninput: move |e| srv_port.set(e.value()) }
                                label { "protocol" }
                                select { value: "{srv_proto}", onchange: move |e| srv_proto.set(e.value()),
                                    option { value: "https", "https" }
                                    option { value: "tcp", "tcp" }
                                }
                                label { "internal hostname" }
                                input { required: true, placeholder: "grafana.core.warp", value: "{srv_host}", oninput: move |e| srv_host.set(e.value()) }
                                label { "access mode" }
                                select { value: "{srv_access}", onchange: move |e| srv_access.set(e.value()),
                                    option { value: "all_peers", "all peers in mesh" }
                                    option { value: "tags", "restricted by tags" }
                                    option { value: "machines", "specific machines" }
                                }
                                label { "allowed tags" }
                                input { placeholder: "admin,server", value: "{srv_tags}", oninput: move |e| srv_tags.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Share private service" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Private Mesh Serves ({snap.serves.len()})" }
                div {
                    if snap.serves.is_empty() {
                        div { class: "empty", "No private mesh serves active." }
                    } else {
                        table {
                            thead { tr { th { "internal hostname" } th { "target" } th { "protocol" } th { "access control" } th { class: "num", "sessions" } th { "status" } th { "" } } }
                            tbody {
                                for s in &snap.serves {
                                    {
                                        let dev = snap.devices.iter().find(|d| d.endpoint_id == s.endpoint_id);
                                        let dev_link = dev.map(|d| (d.endpoint_id.clone(), d.name.clone()));
                                        let sid = s.id.clone();
                                        let sid_exp = s.id.clone();
                                        let sep = s.endpoint_id.clone();
                                        let c = transport.clone();
                                        let sess_list: Vec<_> = snap
                                            .serve_sessions
                                            .iter()
                                            .filter(|ss| ss.serve_id == s.id)
                                            .cloned()
                                            .collect();
                                        let is_open = expanded_serve().as_deref() == Some(s.id.as_str());
                                        let sess_count = s.active_sessions.max(sess_list.len() as u32);
                                        rsx! {
                                            tr {
                                                td {
                                                    code { "{s.internal_hostname}" }
                                                    if let Some(err) = &s.error_message {
                                                        span { class: "sub", Badge { label: err.clone(), tone: StatusTone::Fail } }
                                                    }
                                                }
                                                td {
                                                    if let Some((ep, dname)) = dev_link {
                                                        a {
                                                            class: "peer-link",
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                on_navigate.call(WarpRoute::DeviceDetail { id: ep.clone() });
                                                            },
                                                            "{dname}"
                                                        }
                                                        code { ":{s.local_port}" }
                                                    } else {
                                                        code { ":{s.local_port}" }
                                                    }
                                                }
                                                td { Badge { label: s.protocol.clone(), tone: StatusTone::None } }
                                                td {
                                                    span { class: "tag-list",
                                                        Badge { label: s.access_mode.clone(), tone: StatusTone::None }
                                                        for tg in &s.allowed_tags {
                                                            Badge { label: tg.clone(), tone: StatusTone::None }
                                                        }
                                                    }
                                                }
                                                td { class: "num", "{sess_count}" }
                                                td { Badge { label: s.status.clone(), tone: if s.status == "active" { StatusTone::Ok } else { StatusTone::None } } }
                                                td { class: "num",
                                                    div { class: "inline-actions",
                                                        button {
                                                            r#type: "button",
                                                            class: "ghost small",
                                                            onclick: move |_| {
                                                                if is_open {
                                                                    expanded_serve.set(None);
                                                                } else {
                                                                    expanded_serve.set(Some(sid_exp.clone()));
                                                                }
                                                            },
                                                            if is_open { "Hide peers" } else { "Peers ({sess_list.len()})" }
                                                        }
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
                                            if is_open {
                                                tr { class: "drawer-row",
                                                    td { colspan: "7",
                                                        if sess_list.is_empty() {
                                                            span { class: "mute", "No active peer sessions recorded for this serve." }
                                                        } else {
                                                            table {
                                                                thead { tr { th { "peer" } th { "connected" } th { "bytes in / out" } th { "last seen" } } }
                                                                tbody {
                                                                    for ss in &sess_list {
                                                                        {
                                                                            let peer_lbl = ss
                                                                                .peer_hostname
                                                                                .clone()
                                                                                .unwrap_or_else(|| short_id(&ss.peer_endpoint_id, 12));
                                                                            rsx! {
                                                                                tr {
                                                                                    td { code { "{peer_lbl}" } }
                                                                                    td { class: "mute", "{fmt_when(Some(&ss.connected_at))}" }
                                                                                    td { code { "{format_bytes(ss.bytes_in)} / {format_bytes(ss.bytes_out)}" } }
                                                                                    td { class: "mute", "{fmt_when(Some(&ss.last_seen_at))}" }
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
            }
        }

        if cur_tab == "ssh" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add SSH policy"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_org = snap.organizations.first().map(|o| o.slug.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let org_val = if ssh_org().is_empty() { fb_org.clone() } else { ssh_org() };
                                    let rec_val = ssh_recorder().trim().to_owned();
                                    let req = AddSshPolicyReq {
                                        org: org_val,
                                        name: ssh_name(),
                                        src: ssh_src(),
                                        dst: ssh_dst(),
                                        allowed_users: split_csv(&ssh_users()),
                                        record_session: ssh_record(),
                                        action: ssh_action(),
                                        recorder: if rec_val.is_empty() { None } else { Some(rec_val) },
                                        enforce_recorder: ssh_enforce_rec(),
                                        check_period_secs: ssh_check_secs().trim().parse().ok(),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_ssh_policy(&client, req).await {
                                            Ok(r) => {
                                                ssh_name.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{ssh_org}", onchange: move |e| ssh_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "rule name" }
                                input { required: true, placeholder: "devs-ssh-staging", value: "{ssh_name}", oninput: move |e| ssh_name.set(e.value()) }
                                label { "source" }
                                input { required: true, value: "{ssh_src}", oninput: move |e| ssh_src.set(e.value()) }
                                label { "destination" }
                                input { required: true, value: "{ssh_dst}", oninput: move |e| ssh_dst.set(e.value()) }
                                label { "allowed OS users" }
                                input { value: "{ssh_users}", oninput: move |e| ssh_users.set(e.value()) }
                                label { "action" }
                                select { value: "{ssh_action}", onchange: move |e| ssh_action.set(e.value()),
                                    option { value: "allow", "allow" }
                                    option { value: "deny", "deny" }
                                }
                                label { "check period (s)" }
                                input { r#type: "number", min: "60", placeholder: "optional (e.g. 3600)", value: "{ssh_check_secs}", oninput: move |e| ssh_check_secs.set(e.value()) }
                                label { "recorder endpoint" }
                                input { placeholder: "optional recorder ID", value: "{ssh_recorder}", oninput: move |e| ssh_recorder.set(e.value()) }
                            }
                            div { class: "options",
                                label { class: "choice",
                                    input { r#type: "checkbox", checked: ssh_record(), onchange: move |e| ssh_record.set(e.checked()) }
                                    b { "Record SSH session" }
                                    span { "capture asciinema/audit transcript for sessions matching this policy" }
                                }
                                label { class: "choice",
                                    input { r#type: "checkbox", checked: ssh_enforce_rec(), onchange: move |e| ssh_enforce_rec.set(e.checked()) }
                                    b { "Enforce recorder (fail-closed)" }
                                    span { "deny SSH session if recorder is unreachable" }
                                }
                            }
                            div { class: "actions", button { r#type: "submit", "Add SSH policy" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "SSH Sessions ({snap.ssh_sessions.len()})" }
                div {
                    if snap.ssh_sessions.is_empty() {
                        div { class: "empty", "No SSH sessions recorded." }
                    } else {
                        table {
                            thead { tr { th { "session" } th { "recording" } th { "status" } th { "started" } th { "" } } }
                            tbody {
                                for s in &snap.ssh_sessions {
                                    {
                                        let src = snap.devices.iter().find(|d| d.endpoint_id == s.source_endpoint_id).map(|d| d.name.clone()).unwrap_or_else(|| short_id(&s.source_endpoint_id, 12));
                                        let dst = snap.devices.iter().find(|d| d.endpoint_id == s.target_endpoint_id).map(|d| d.name.clone()).unwrap_or_else(|| short_id(&s.target_endpoint_id, 12));
                                        let sid_kill = s.id.clone();
                                        let sep_kill = s.target_endpoint_id.clone();
                                        let sid_play = s.id.clone();
                                        let rec_meta = snap.ssh_recordings.iter().find(|r| r.session_id == s.id);
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        let tone = match s.status.as_str() {
                                            "active" => StatusTone::Ok,
                                            "terminated" => StatusTone::Fail,
                                            _ => StatusTone::None,
                                        };
                                        rsx! {
                                            tr {
                                                td { code { "{src}" } " → " b { "{s.target_user}@{dst}" } }
                                                td {
                                                    if s.recorded {
                                                        Badge { label: "recorded", tone: StatusTone::Ok }
                                                        if let Some(rm) = rec_meta {
                                                            if rm.s3_key.is_some() {
                                                                " "
                                                                Badge { label: "S3", tone: StatusTone::None }
                                                            }
                                                        }
                                                    } else {
                                                        span { class: "mute", "unrecorded" }
                                                    }
                                                }
                                                td { Badge { label: s.status.clone(), tone } }
                                                td { class: "mute", "{fmt_when(Some(&s.started_at))}" }
                                                td { class: "num",
                                                    div { class: "inline-actions",
                                                        if s.status == "active" {
                                                            ConfirmButton {
                                                                label: "Kill".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c1.clone();
                                                                    let req = KillSshReq {
                                                                        session_id: sid_kill.clone(),
                                                                        endpoint_id: Some(sep_kill.clone()),
                                                                        reason: None,
                                                                    };
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.kill_ssh(&client, req).await {
                                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                }
                                                            }
                                                        } else {
                                                            span { class: "mute", "{fmt_when(s.ended_at.as_deref())}" }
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

            if let Some(rec) = active_rec {
                {
                    let (hdr, lines) = parse_asciicast_v2(&rec.content);
                    let q = cast_search().trim().to_ascii_lowercase();
                    let filtered_lines: Vec<_> = lines
                        .iter()
                        .filter(|l| q.is_empty() || l.text.to_ascii_lowercase().contains(&q))
                        .collect();
                    let dl_href = format!(
                        "/bff/v1/warp/ssh/{}/recording.cast",
                        encode_segment(&rec.session_id)
                    );
                    let raw_mode = cast_raw();
                    rsx! {
                        section { class: "set",
                            h3 { "SSH Recording · {short_id(&rec.session_id, 14)}" }
                            div {
                                div { class: "cast-toolbar",
                                    div { class: "inline-actions",
                                        Badge { label: rec.format.clone(), tone: StatusTone::None }
                                        if let Some(h) = &hdr {
                                            Badge { label: format!("{}×{}", h.width, h.height), tone: StatusTone::None }
                                        }
                                        if let Some(sha) = &rec.content_sha256 {
                                            Badge { label: format!("sha256:{}", short_id(sha, 10)), tone: StatusTone::Ok }
                                        }
                                        if rec.s3_key.is_some() {
                                            Badge { label: "S3 offloaded", tone: StatusTone::Ok }
                                        }
                                    }
                                    div { class: "inline-actions",
                                        input {
                                            placeholder: "Search transcript…",
                                            value: "{cast_search}",
                                            oninput: move |e| cast_search.set(e.value()),
                                        }
                                        button {
                                            r#type: "button",
                                            class: "ghost small",
                                            onclick: move |_| cast_raw.set(!raw_mode),
                                            if raw_mode { "Transcript" } else { "Raw" }
                                        }
                                        a {
                                            class: "button ghost small",
                                            href: "{dl_href}",
                                            download: "{rec.session_id}.cast",
                                            "Download .cast"
                                        }
                                        button {
                                            r#type: "button",
                                            class: "ghost small",
                                            onclick: move |_| store.write().active_recording = None,
                                            "Close"
                                        }
                                    }
                                }
                                if raw_mode || lines.is_empty() {
                                    pre { class: "logview", "{rec.content}" }
                                } else {
                                    div { class: "cast-viewer",
                                        for line in filtered_lines {
                                            div { class: "cast-line",
                                                span { class: "cast-ts", "{format_cast_time(line.time_secs)}" }
                                                span { class: "cast-txt", "{line.text}" }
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
                h3 { "SSH Access Policies ({snap.ssh_policies.len()})" }
                div {
                    if snap.ssh_policies.is_empty() {
                        div { class: "empty", "No SSH access policies configured." }
                    } else {
                        table {
                            thead { tr { th { class: "num", "prio" } th { "policy" } th { "action" } th { "match" } th { "users" } th { "recording & check" } th { "" } } }
                            tbody {
                                for p in &snap.ssh_policies {
                                    {
                                        let pid = p.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { class: "num", "{p.priority}" }
                                                td { b { "{p.name}" } }
                                                td { Badge { label: p.action.clone(), tone: if p.action == "allow" { StatusTone::Ok } else { StatusTone::Fail } } }
                                                td { code { "{p.src}" } " → " code { "{p.dst}" } }
                                                td {
                                                    span { class: "tag-list",
                                                        for u in &p.allowed_users {
                                                            code { "{u}" }
                                                        }
                                                    }
                                                }
                                                td {
                                                    span { class: "tag-list",
                                                        if p.record_session {
                                                            Badge { label: "recorded", tone: StatusTone::Ok }
                                                        } else {
                                                            span { class: "mute", "no" }
                                                        }
                                                        if p.enforce_recorder {
                                                            Badge { label: "enforced", tone: StatusTone::Warn }
                                                        }
                                                        if let Some(secs) = p.check_period_secs {
                                                            Badge { label: format!("check {secs}s"), tone: StatusTone::None }
                                                        }
                                                        if let Some(rec) = &p.recorder {
                                                            Badge { label: format!("rec:{}", short_id(rec, 8)), tone: StatusTone::None }
                                                        }
                                                    }
                                                }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = pid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_ssh_policy(&client, &id).await {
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

        if cur_tab == "transfers" {
            section { class: "set",
                h3 { "Peer-to-Peer File Transfers ({snap.transfers.len()})" }
                div {
                    if snap.transfers.is_empty() {
                        div { class: "empty", "No file transfers recorded." }
                    } else {
                        table { class: "record-table",
                            thead { tr { th { "file" } th { class: "num", "size" } th { "progress" } th { "route" } th { "status" } th { "created" } th { "decision" } } }
                            tbody {
                                for x in &snap.transfers {
                                    {
                                        let from = snap.devices.iter().find(|d| d.endpoint_id == x.sender_endpoint_id).map(|d| d.name.clone()).unwrap_or_else(|| short_id(&x.sender_endpoint_id, 12));
                                        let to = snap.devices.iter().find(|d| d.endpoint_id == x.receiver_endpoint_id).map(|d| d.name.clone()).unwrap_or_else(|| short_id(&x.receiver_endpoint_id, 12));
                                        let tid1 = x.id.clone();
                                        let tid2 = x.id.clone();
                                        let recv1 = x.receiver_endpoint_id.clone();
                                        let recv2 = x.receiver_endpoint_id.clone();
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        let tone = transfer_tone(&x.status);
                                        let ratio = (x.progress_pct as f64 / 100.0).clamp(0.0, 1.0);
                                        rsx! {
                                            tr {
                                                td { "data-label": "File",
                                                    b { "{x.filename}" }
                                                    if !x.blake3_hash.is_empty() {
                                                        span { class: "sub",
                                                            code { "blake3:{short_id(&x.blake3_hash, 12)}" }
                                                            " "
                                                            CopyButton { text: x.blake3_hash.clone(), title: "Copy BLAKE3 hash".to_owned() }
                                                        }
                                                    }
                                                    if let Some(err) = &x.error {
                                                        span { class: "sub", Badge { label: err.clone(), tone: StatusTone::Fail } }
                                                    }
                                                }
                                                td { "data-label": "Size", class: "num", "{format_bytes(x.size_bytes)}" }
                                                td { "data-label": "Progress",
                                                    div { class: "progress-inline",
                                                        UsageBar { ratio }
                                                        if x.bytes_transferred > 0 {
                                                            span { class: "sub", "{format_bytes(x.bytes_transferred)}" }
                                                        }
                                                    }
                                                }
                                                td { "data-label": "Route", code { "{from}" } " → " code { "{to}" } }
                                                td { "data-label": "Status", Badge { label: x.status.clone(), tone } }
                                                td { "data-label": "Created", class: "mute", "{fmt_when(Some(&x.created_at))}" }
                                                td { "data-label": "",
                                                    if x.status == "pending" {
                                                        div { class: "inline-actions",
                                                            button {
                                                                r#type: "button",
                                                                class: "small",
                                                                onclick: move |_| {
                                                                    let client = c1.clone();
                                                                    let req = TransferActionReq {
                                                                        transfer_id: tid1.clone(),
                                                                        endpoint_id: Some(recv1.clone()),
                                                                    };
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.accept_transfer(&client, req).await {
                                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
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
                                                                    let req = TransferActionReq {
                                                                        transfer_id: tid2.clone(),
                                                                        endpoint_id: Some(recv2.clone()),
                                                                    };
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.reject_transfer(&client, req).await {
                                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Reject"
                                                            }
                                                        }
                                                    } else {
                                                        span { class: "mute", "—" }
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
                h3 { "Device Send Consent Policies" }
                div {
                    if snap.devices.is_empty() {
                        div { class: "empty", "No devices enrolled." }
                    } else {
                        table { class: "record-table",
                            thead { tr { th { "device" } th { "mesh ip" } th { "inbox & blobs" } th { "current policy" } th { "update" } } }
                            tbody {
                                for d in &snap.devices {
                                    {
                                        let cur_mode = d.send_consent.as_deref().unwrap_or("prompt").to_owned();
                                        let selected_mode = consent_drafts
                                            .read()
                                            .get(&d.endpoint_id)
                                            .cloned()
                                            .unwrap_or_else(|| cur_mode.clone());
                                        let ep_link = d.endpoint_id.clone();
                                        let ep_chg = d.endpoint_id.clone();
                                        let ep_save = d.endpoint_id.clone();
                                        let mode_save = selected_mode.clone();
                                        let c = transport.clone();
                                        let tone = match cur_mode.as_str() {
                                            "auto_accept" => StatusTone::Ok,
                                            "deny" => StatusTone::Fail,
                                            _ => StatusTone::Warn,
                                        };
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
                                                        "{d.name}"
                                                    }
                                                }
                                                td { "data-label": "Mesh IP", code { "{d.assigned_ip.as_deref().unwrap_or(\"—\")}" } }
                                                td { "data-label": "Inbox",
                                                    code { "{d.send_inbox_path.as_deref().unwrap_or(\"default\")}" }
                                                    if d.send_pin_blobs {
                                                        " "
                                                        Badge { label: "pin", tone: StatusTone::Ok }
                                                    }
                                                }
                                                td { "data-label": "Policy", Badge { label: cur_mode, tone } }
                                                td { "data-label": "",
                                                    form {
                                                        class: "inline",
                                                        onsubmit: move |ev: FormEvent| {
                                                            ev.prevent_default();
                                                            let client = c.clone();
                                                            let id = ep_save.clone();
                                                            let m = mode_save.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.set_send_consent(&client, &id, m).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        select {
                                                            aria_label: "Send consent for {d.name}",
                                                            value: "{selected_mode}",
                                                            onchange: move |e| {
                                                                consent_drafts.write().insert(ep_chg.clone(), e.value());
                                                            },
                                                            option { value: "auto_accept", "auto_accept" }
                                                            option { value: "prompt", "prompt" }
                                                            option { value: "deny", "deny" }
                                                        }
                                                        button { r#type: "submit", class: "ghost small", "Save" }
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

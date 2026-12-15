//! Edges, Custom Domains, Internal Mesh CA, and Connectivity Relays page.

use super::{IssuedBanner, edge_tone};
use crate::protocol::{
    AddDomainReq, CreateEdgeReq, CreateRelayReq, MintedWarpToken, WarpSnapshot,
    build_edge_forward_auth_cmd, fmt_when, format_month_ym, short_id,
};
use crate::state::WarpStore;
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, CopyButton, Icon, PageBand, SparkPoint, Sparkline},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn EdgesView(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    initial_tab: String,
    minted: Option<MintedWarpToken>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tab = use_signal(move || {
        if initial_tab.is_empty() {
            "edges".to_owned()
        } else {
            initial_tab.clone()
        }
    });

    let default_org = snap
        .organizations
        .first()
        .map(|o| o.slug.clone())
        .unwrap_or_default();

    let mut edge_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut edge_name = use_signal(String::new);
    let mut edge_dom = use_signal(String::new);
    let mut edge_reg = use_signal(|| "eu-central".to_owned());
    let mut edge_cap = use_signal(|| "200".to_owned());
    let mut edge_ttl = use_signal(|| "60".to_owned());

    let mut dom_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut dom_name = use_signal(String::new);
    let mut dom_edge = use_signal(String::new);
    let mut dom_tls = use_signal(|| "wildcard_cert".to_owned());
    let mut ca_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });

    let mut rel_org = use_signal(String::new);
    let mut rel_name = use_signal(String::new);
    let mut rel_url = use_signal(String::new);
    let mut rel_reg = use_signal(|| "eu-central".to_owned());

    let mut fa_url = use_signal(|| "http://127.0.0.1:9091/api/authz/forward-auth".to_owned());
    let mut fa_headers = use_signal(|| "Remote-User,Remote-Groups,Remote-Email".to_owned());
    let mut fa_redirect = use_signal(|| "https://auth.bresilla.com".to_owned());
    let mut fa_secret = use_signal(String::new);
    let mut jwks_url = use_signal(String::new);
    let mut jwks_issuer = use_signal(String::new);
    let mut jwks_aud = use_signal(String::new);

    let cur_tab = tab();
    let tabs = vec![
        BandTab {
            id: "edges".to_owned(),
            label: "Public Edges".to_owned(),
            icon: "globe".to_owned(),
            count: Some(snap.edges.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "edges",
        },
        BandTab {
            id: "domains".to_owned(),
            label: "Domains & CA".to_owned(),
            icon: "key".to_owned(),
            count: Some(snap.domains.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "domains",
        },
        BandTab {
            id: "relays".to_owned(),
            label: "Relays".to_owned(),
            icon: "server".to_owned(),
            count: Some(snap.relays.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "relays",
        },
    ];

    rsx! {
        PageBand {
            title: "Edges & Domains".to_owned(),
            icon: "globe".to_owned(),
            summary: Some(rsx! {
                super::RefreshControls {}
                span { "{snap.stats.edges_healthy}/{snap.stats.edges_total} edges · {snap.domains.len()} domains · {snap.internal_cas.len()} internal CA · {snap.stats.relays_healthy}/{snap.stats.relays_total} relays" }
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

        if cur_tab == "edges" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Register public edge"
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
                                    let o = if edge_org().is_empty() { fb_org.clone() } else { edge_org() };
                                    let req = CreateEdgeReq {
                                        org: o,
                                        name: edge_name(),
                                        domain: edge_dom(),
                                        region: edge_reg(),
                                        capacity_limit: edge_cap().parse().unwrap_or(200),
                                        ttl_minutes: edge_ttl().parse().unwrap_or(60),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_edge(&client, req).await {
                                            Ok(_) => {
                                                edge_name.set(String::new());
                                                edge_dom.set(String::new());
                                                on_flash.call(Flash::success("Created edge & minted registration token"));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{edge_org}", onchange: move |e| edge_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "edge name" }
                                input { required: true, placeholder: "gate-eu-2", value: "{edge_name}", oninput: move |e| edge_name.set(e.value()) }
                                label { "wildcard domain" }
                                input { required: true, placeholder: "apps.bresilla.com", value: "{edge_dom}", oninput: move |e| edge_dom.set(e.value()) }
                                label { "region" }
                                input { value: "{edge_reg}", oninput: move |e| edge_reg.set(e.value()) }
                                label { "capacity" }
                                input { r#type: "number", min: "1", value: "{edge_cap}", oninput: move |e| edge_cap.set(e.value()) }
                                label { "token TTL (min)" }
                                input { r#type: "number", min: "5", value: "{edge_ttl}", oninput: move |e| edge_ttl.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Create edge & mint token" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Public HTTPS Edges ({snap.edges.len()})" }
                div {
                    if snap.edges.is_empty() {
                        div { class: "empty", "No public edges registered." }
                    } else {
                        table {
                            thead { tr { th { "edge" } th { "domain" } th { "status" } th { "cert expiry" } th { "tunnels" } th { "heartbeat" } th { "" } } }
                            tbody {
                                for ed in &snap.edges {
                                    {
                                        let eid_tok = ed.id.clone();
                                        let eid_del = ed.id.clone();
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        let hb_pts: Vec<SparkPoint> = snap
                                            .edge_heartbeats
                                            .iter()
                                            .filter(|h| h.edge_id == ed.id)
                                            .rev()
                                            .take(24)
                                            .map(|h| SparkPoint {
                                                label: fmt_when(Some(&h.recorded_at)),
                                                value: h.active_tunnels as f64,
                                                display: format!("{} tunnels", h.active_tunnels),
                                            })
                                            .collect();
                                        rsx! {
                                            tr {
                                                td {
                                                    b { "{ed.name}" }
                                                    span { class: "sub", "{ed.region} · {ed.public_ip.as_deref().unwrap_or(\"unregistered\")}" }
                                                }
                                                td { code { "*.{ed.domain}" } }
                                                td { Badge { label: ed.status.clone(), tone: edge_tone(&ed.status) } }
                                                td {
                                                    if let Some(cv) = &ed.cert_valid_until {
                                                        Badge { label: fmt_when(Some(cv)), tone: StatusTone::Ok }
                                                    } else {
                                                        span { class: "mute", "—" }
                                                    }
                                                }
                                                td {
                                                    div { class: "inline-actions",
                                                        span { "{ed.active_tunnels} / {ed.capacity_limit}" }
                                                        if hb_pts.len() >= 2 {
                                                            Sparkline { points: hb_pts, width: 72, height: 22 }
                                                        }
                                                    }
                                                }
                                                td { class: "mute", "{fmt_when(ed.last_heartbeat_at.as_deref())}" }
                                                td { class: "num",
                                                    details { class: "menu",
                                                        summary { "Manage" }
                                                        div {
                                                            button {
                                                                r#type: "button",
                                                                class: "small",
                                                                onclick: move |_| {
                                                                    let client = c1.clone();
                                                                    let id = eid_tok.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.mint_edge_token(&client, &id, 60).await {
                                                                            Ok(_) => on_flash.call(Flash::success("Minted edge registration token")),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Mint registration token"
                                                            }
                                                            ConfirmButton {
                                                                label: "Delete edge".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c2.clone();
                                                                    let id = eid_del.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.delete_edge(&client, &id).await {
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
            {
                let ctrl = if snap.ops.control_url.is_empty() {
                    "https://warp.bresilla.com"
                } else {
                    snap.ops.control_url.as_str()
                };
                let dom = if snap.ops.edge_domain.is_empty() {
                    "bresilla.app"
                } else {
                    snap.ops.edge_domain.as_str()
                };
                let edge_cmd = build_edge_forward_auth_cmd(
                    ctrl,
                    dom,
                    &fa_url(),
                    &fa_headers(),
                    &fa_redirect(),
                    &fa_secret(),
                    &jwks_url(),
                    &jwks_issuer(),
                    &jwks_aud(),
                );
                rsx! {
                    section { class: "set",
                        h3 { "Forward-Auth & JWKS Edge Config Generator" }
                        div {
                            div { class: "fields", style: "margin-bottom: var(--s3);",
                                label { "forward-auth URL" }
                                input { placeholder: "http://127.0.0.1:9091/api/authz/forward-auth", value: "{fa_url}", oninput: move |e| fa_url.set(e.value()) }
                                label { "copy headers" }
                                input { placeholder: "Remote-User,Remote-Groups", value: "{fa_headers}", oninput: move |e| fa_headers.set(e.value()) }
                                label { "login redirect" }
                                input { placeholder: "https://auth.bresilla.com", value: "{fa_redirect}", oninput: move |e| fa_redirect.set(e.value()) }
                                label { "secret file" }
                                input { placeholder: "/run/secrets/warp-forward-auth", value: "{fa_secret}", oninput: move |e| fa_secret.set(e.value()) }
                                label { "JWKS URL" }
                                input { placeholder: "https://auth.bresilla.com/jwks.json", value: "{jwks_url}", oninput: move |e| jwks_url.set(e.value()) }
                                label { "JWKS issuer" }
                                input { placeholder: "https://auth.bresilla.com", value: "{jwks_issuer}", oninput: move |e| jwks_issuer.set(e.value()) }
                                label { "JWKS audience" }
                                input { placeholder: "warp-edge", value: "{jwks_aud}", oninput: move |e| jwks_aud.set(e.value()) }
                            }
                            div { class: "cmd",
                                CopyButton { text: edge_cmd.clone(), title: "Copy warp edge run command".to_owned() }
                                pre { "{edge_cmd}" }
                            }
                        }
                    }
                }
            }
        }

        if cur_tab == "domains" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add custom domain"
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
                                    let o = if dom_org().is_empty() { fb_org.clone() } else { dom_org() };
                                    let ed = dom_edge().trim().to_owned();
                                    let req = AddDomainReq {
                                        org: o,
                                        domain: dom_name(),
                                        edge_id: if ed.is_empty() { None } else { Some(ed) },
                                        tls_mode: dom_tls(),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_domain(&client, req).await {
                                            Ok(r) => {
                                                dom_name.set(String::new());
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
                                select { value: "{dom_org}", onchange: move |e| dom_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "domain" }
                                input { required: true, placeholder: "apps.bresilla.com", value: "{dom_name}", oninput: move |e| dom_name.set(e.value()) }
                                label { "target edge" }
                                select { value: "{dom_edge}", onchange: move |e| dom_edge.set(e.value()),
                                    option { value: "", "Internal mesh CA (no public edge)" }
                                    for ed in &snap.edges {
                                        option { value: "{ed.id}", "{ed.name} ({ed.region})" }
                                    }
                                }
                                label { "TLS mode" }
                                select { value: "{dom_tls}", onchange: move |e| dom_tls.set(e.value()),
                                    option { value: "wildcard_cert", "wildcard TLS cert" }
                                    option { value: "acme_http01", "ACME HTTP-01" }
                                    option { value: "internal_ca", "Internal Mesh CA" }
                                }
                            }
                            div { class: "actions", button { r#type: "submit", "Add custom domain" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Custom & Wildcard Domains ({snap.domains.len()})" }
                div {
                    if snap.domains.is_empty() {
                        div { class: "empty", "No custom domains configured." }
                    } else {
                        table {
                            thead { tr { th { "domain" } th { "edge" } th { "TLS mode" } th { "verification" } th { "cert expires" } th { "" } } }
                            tbody {
                                for d in &snap.domains {
                                    {
                                        let ed = d.edge_id.as_deref().and_then(|eid| snap.edges.iter().find(|e| e.id == eid));
                                        let did = d.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { b { "{d.domain}" } }
                                                td {
                                                    if let Some(edge) = ed {
                                                        "{edge.name}"
                                                    } else {
                                                        span { class: "mute", "internal mesh" }
                                                    }
                                                }
                                                td { Badge { label: d.tls_mode.clone(), tone: StatusTone::None } }
                                                td { Badge { label: if d.verified { "verified" } else { "pending DNS" }, tone: if d.verified { StatusTone::Ok } else { StatusTone::Warn } } }
                                                td { class: "mute", "{fmt_when(d.cert_valid_until.as_deref())}" }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = did.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_domain(&client, &id).await {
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
                h3 { "Internal Mesh Certificate Authority ({snap.internal_cas.len()})" }
                div {
                    if snap.internal_cas.is_empty() {
                        div { class: "empty", "No internal CA certificates provisioned yet." }
                    } else {
                        table {
                            thead { tr { th { "common name" } th { "status" } th { class: "num", "issued certs" } th { "valid until" } } }
                            tbody {
                                for ca in &snap.internal_cas {
                                    {
                                        let tone = match ca.status.as_str() {
                                            "active" => StatusTone::Ok,
                                            "rotated" => StatusTone::Warn,
                                            _ => StatusTone::Fail,
                                        };
                                        rsx! {
                                            tr {
                                                td {
                                                    b { "{ca.common_name}" }
                                                    span { class: "sub", code { "{ca.fingerprint}" } }
                                                }
                                                td { Badge { label: ca.status.clone(), tone } }
                                                td { class: "num", "{ca.issued_certs}" }
                                                td { class: "mute", "{fmt_when(Some(&ca.not_after))}" }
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
                            let fb_org = snap.organizations.first().map(|o| o.slug.clone()).unwrap_or_default();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let o = if ca_org().is_empty() { fb_org.clone() } else { ca_org() };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.rotate_ca(&client, o).await {
                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            }
                        },
                        select { value: "{ca_org}", onchange: move |e| ca_org.set(e.value()),
                            for o in &snap.organizations {
                                option { value: "{o.slug}", "{o.name} ({o.slug})" }
                            }
                        }
                        button { r#type: "submit", class: "ghost small", "Rotate Internal CA" }
                    }
                }
            }

            section { class: "set",
                h3 { "Internal Leaf Certificates ({snap.internal_certificates.len()})" }
                div {
                    if snap.internal_certificates.is_empty() {
                        div { class: "empty", "No internal leaf certificates issued yet." }
                    } else {
                        table {
                            thead { tr { th { "hostname" } th { "device" } th { "fingerprint" } th { "validity" } th { "status" } } }
                            tbody {
                                for cert in &snap.internal_certificates {
                                    {
                                        let dev_name = snap
                                            .devices
                                            .iter()
                                            .find(|d| d.endpoint_id == cert.endpoint_id)
                                            .map(|d| d.name.clone())
                                            .unwrap_or_else(|| short_id(&cert.endpoint_id, 12));
                                        let revoked = cert.revoked_at.is_some();
                                        rsx! {
                                            tr {
                                                td { code { "{cert.hostname}" } }
                                                td { "{dev_name}" }
                                                td { code { "{short_id(&cert.fingerprint_sha256, 18)}" } }
                                                td { class: "mute", "{fmt_when(Some(&cert.not_before))} → {fmt_when(Some(&cert.not_after))}" }
                                                td {
                                                    Badge {
                                                        label: if revoked { "revoked" } else { "active" },
                                                        tone: if revoked { StatusTone::Fail } else { StatusTone::Ok }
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

        if cur_tab == "relays" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Register connectivity relay"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let o = rel_org().trim().to_owned();
                                    let req = CreateRelayReq {
                                        org: if o.is_empty() { None } else { Some(o) },
                                        name: rel_name(),
                                        url: rel_url(),
                                        region: rel_reg(),
                                        ttl_minutes: 60,
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_relay(&client, req).await {
                                            Ok(_) => {
                                                rel_name.set(String::new());
                                                rel_url.set(String::new());
                                                on_flash.call(Flash::success("Created relay & minted registration token"));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{rel_org}", onchange: move |e| rel_org.set(e.value()),
                                    option { value: "", "Deployment-wide" }
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "relay name" }
                                input { required: true, placeholder: "relay-nbg", value: "{rel_name}", oninput: move |e| rel_name.set(e.value()) }
                                label { "relay URL" }
                                input { required: true, placeholder: "https://relay2.bresilla.com", value: "{rel_url}", oninput: move |e| rel_url.set(e.value()) }
                                label { "region" }
                                input { value: "{rel_reg}", oninput: move |e| rel_reg.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Create relay & mint token" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Connectivity Relays ({snap.relays.len()})" }
                div {
                    if snap.relays.is_empty() {
                        div { class: "empty", "No connectivity relays registered." }
                    } else {
                        table {
                            thead { tr { th { "relay" } th { "url" } th { "status" } th { "sessions" } th { "mode" } th { "" } } }
                            tbody {
                                for r in &snap.relays {
                                    {
                                        let rid_tok = r.id.clone();
                                        let rid_del = r.id.clone();
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        let st_status = if r.status == "suspended" { "disabled" } else { r.status.as_str() };
                                        let rhb_pts: Vec<SparkPoint> = snap
                                            .relay_heartbeats
                                            .iter()
                                            .filter(|h| h.relay_id == r.id)
                                            .rev()
                                            .take(24)
                                            .map(|h| SparkPoint {
                                                label: fmt_when(Some(&h.recorded_at)),
                                                value: h.active_connections as f64,
                                                display: format!("{} conn · {}", h.active_connections, format_bytes(h.bytes_forwarded)),
                                            })
                                            .collect();
                                        rsx! {
                                            tr {
                                                td {
                                                    b { "{r.name}" }
                                                    span { class: "sub", "{r.region}" }
                                                }
                                                td { code { "{r.url}" } }
                                                td { Badge { label: r.status.clone(), tone: edge_tone(st_status) } }
                                                td {
                                                    if rhb_pts.len() >= 2 {
                                                        Sparkline { points: rhb_pts, width: 76, height: 22 }
                                                    } else {
                                                        span { class: "mute", "—" }
                                                    }
                                                }
                                                td {
                                                    span { class: "tag-list",
                                                        Badge { label: if r.qad_enabled { "QAD" } else { "no-QAD" }, tone: if r.qad_enabled { StatusTone::Ok } else { StatusTone::None } }
                                                        Badge { label: r.access_mode.clone(), tone: StatusTone::None }
                                                    }
                                                }
                                                td { class: "num",
                                                    details { class: "menu",
                                                        summary { "Manage" }
                                                        div {
                                                            button {
                                                                r#type: "button",
                                                                class: "small",
                                                                onclick: move |_| {
                                                                    let client = c1.clone();
                                                                    let id = rid_tok.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.mint_relay_token(&client, &id, 60).await {
                                                                            Ok(_) => on_flash.call(Flash::success("Minted relay registration token")),
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Mint relay token"
                                                            }
                                                            ConfirmButton {
                                                                label: "Delete relay".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c2.clone();
                                                                    let id = rid_del.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.delete_relay(&client, &id).await {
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
            section { class: "set",
                h3 { "Monthly Relay & Tunnel Usage ({snap.org_usage.len()})" }
                div {
                    if snap.org_usage.is_empty() {
                        div { class: "empty", "No monthly usage records yet." }
                    } else {
                        table {
                            thead { tr { th { "organization" } th { "month" } th { class: "num", "relay bytes" } th { class: "num", "public tunnel bytes" } th { "updated" } } }
                            tbody {
                                for u in &snap.org_usage {
                                    {
                                        let org_lbl = snap
                                            .organizations
                                            .iter()
                                            .find(|o| o.id == u.organization_id)
                                            .map(|o| o.name.clone())
                                            .unwrap_or_else(|| short_id(&u.organization_id, 12));
                                        rsx! {
                                            tr {
                                                td { b { "{org_lbl}" } }
                                                td { code { "{format_month_ym(u.month)}" } }
                                                td { class: "num", code { "{format_bytes(u.relay_bytes)}" } }
                                                td { class: "num", code { "{format_bytes(u.public_tunnel_bytes)}" } }
                                                td { class: "mute", "{fmt_when(Some(&u.updated_at))}" }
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

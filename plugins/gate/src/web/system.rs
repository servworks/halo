//! Gate System & PQ Authority views: Domain & JWKS, Telemetry, PQ Tokens, Token Inspector, Revocations, Policies, Recycle Bin.

use super::{SERVWORKS_AUDIENCES, readyz_tone};
use crate::jws::decode_compact_jws;
use crate::protocol::{
    CreateGateTokenReq, GateGroupPolicy, GateSnapshot, TokenExchangeReq, UpsertPolicyReq,
};
use crate::state::GateStore;
use dioxus::prelude::*;
use halo_core::format::{format_count, format_duration, parse_ttl};
use halo_plugin::{
    kit::{
        Badge, ConfirmButton, CopyButton, EmptyState, Icon, RelativeTime, StatusDot, page_now_secs,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

const TOKEN_CLAIMS_PLACEHOLDER: &str =
    r#"{"silo": {"create_bucket": true}, "bank": {"caches": {"*": {"read": true}}}}"#;
const EXCHANGE_CLAIMS_PLACEHOLDER: &str = r#"{"silo": {"buckets": {"artifacts": {"read": true}}}}"#;

#[component]
pub(crate) fn SystemView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    mut sys_subtab: Signal<String>,
    open_drawer: Signal<Option<String>>,
    mut inspect_seed: Signal<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let active_toks = snap.tokens.iter().filter(|t| !t.is_revoked()).count();
    let tab = sys_subtab();

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "settings".to_owned(), size: 20 }
                span { "System & PQ Authority" }
            }
        }
        nav { class: "tabs", aria_label: "System sections",
            for (id, lbl) in [
                ("domain", "Domain & JWKS".to_owned()),
                ("tokens", format!("PQ Tokens ({active_toks})")),
                ("inspector", "Token Inspector".to_owned()),
                ("revocations", format!("Revocations ({})", snap.revocations.len())),
                ("policies", format!("Policies ({})", snap.policies.len())),
                ("recycle", format!("Recycle Bin ({})", snap.recycle_bin.len())),
            ] {
                button {
                    r#type: "button",
                    class: if tab == id { "on" } else { "" },
                    onclick: move |_| sys_subtab.set(id.to_owned()),
                    "{lbl}"
                }
            }
        }

        if tab == "domain" {
            DomainJwksPanel { transport, store, snap, on_flash }
        } else if tab == "tokens" {
            PqTokensPanel {
                transport,
                store,
                snap,
                initial_open_drawer: open_drawer() == Some("token".to_owned()),
                on_inspect: move |tok: String| {
                    inspect_seed.set(tok);
                    sys_subtab.set("inspector".to_owned());
                },
                on_flash,
            }
        } else if tab == "inspector" {
            TokenInspectorPanel {
                transport,
                store,
                snap,
                seed: inspect_seed,
                on_flash,
            }
        } else if tab == "revocations" {
            RevocationsPanel { snap }
        } else if tab == "policies" {
            PoliciesPanel { transport, store, snap, on_flash }
        } else {
            RecycleBinPanel { transport, store, snap, on_flash }
        }
    }
}

#[component]
fn DomainJwksPanel(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut domain_disp_in = use_signal(String::new);

    let rtone = readyz_tone(&snap.readyz.status);
    let checks_map: Vec<(String, String)> = snap
        .readyz
        .checks
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    (
                        if k == "kanidm" {
                            "directory".to_owned()
                        } else {
                            k.clone()
                        },
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| v.to_string()),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let origin = if snap.domain.public_origin.is_empty() {
        "https://gate.bresilla.com".to_owned()
    } else {
        snap.domain.public_origin.trim_end_matches('/').to_owned()
    };
    let issuer = snap.jwks.issuer.clone().unwrap_or_else(|| origin.clone());
    let primary_pk = snap
        .jwks
        .mldsa65_public_key
        .as_deref()
        .or_else(|| {
            snap.jwks
                .keys
                .iter()
                .find(|k| k.active)
                .map(|k| k.public_key.as_str())
        })
        .unwrap_or("");
    let toml_snippet = format!(
        "[auth.token]\nissuer = \"{issuer}\"\naudience = \"<service>\"\njwks_url = \"{origin}/.well-known/servworks-pq-jwks.json\"\nmldsa65_public_key = \"{primary_pk}\"\nrevocation_poll_url = \"{origin}/api/v1/revocations\"\n"
    );

    let m = &snap.metrics;
    let primary_count = snap.jwks.keys.iter().filter(|k| k.active).count();
    let verify_only_count = snap.jwks.keys.len().saturating_sub(primary_count);

    rsx! {
        // Gate Health & Readyz Checks
        div { class: "id-box",
            div { class: "id-box-head",
                span {
                    StatusDot { tone: rtone }
                    "Gate Authority Readiness"
                    Badge { label: snap.readyz.status.clone(), tone: rtone }
                    if !snap.readyz.version.is_empty() {
                        Badge { label: format!("v{}", snap.readyz.version), tone: StatusTone::None }
                    }
                }
                span { class: "id-mono mute", "{snap.readyz.service}" }
            }
            div { class: "id-box-body",
                if checks_map.is_empty() {
                    span { class: "mute", "No individual subsystem checks reported." }
                } else {
                    div { class: "id-chips",
                        for (cname, cval) in checks_map {
                            {
                                let ct = readyz_tone(&cval);
                                rsx! {
                                    span { class: "id-chip",
                                        StatusDot { tone: ct }
                                        b { "{cname}:" }
                                        span { "{cval}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Live Prometheus Telemetry KPI Tiles
        if m.available {
            div { class: "id-kpis",
                div { class: "id-kpi",
                    span { class: "id-kpi-label", "Auth OK" }
                    span { class: "id-kpi-val", "{format_count(m.auth_ok_total)}" }
                    span { class: "id-kpi-sub", "{format_count(m.auth_denied_total)} denied" }
                }
                div { class: "id-kpi",
                    span { class: "id-kpi-label", "Tokens Minted" }
                    span { class: "id-kpi-val", "{format_count(m.tokens_minted_total)}" }
                    span { class: "id-kpi-sub", "{format_count(m.tokens_revoked_total)} revoked" }
                }
                div { class: "id-kpi",
                    span { class: "id-kpi-label", "Forward Auth OK" }
                    span { class: "id-kpi-val", "{format_count(m.forward_auth_ok_total)}" }
                    span { class: "id-kpi-sub", "{format_count(m.forward_auth_denied_total)} denied" }
                }
                div { class: "id-kpi",
                    span { class: "id-kpi-label", "Directory requests" }
                    span { class: "id-kpi-val", "{format_count(m.kanidm_proxied_total)}" }
                    span { class: "id-kpi-sub", "live /metrics counters" }
                }
            }
        }

        // Domain info
        div { class: "id-box",
            div { class: "id-box-head",
                span { "Domain info" }
                span { class: "id-mono mute", "level {snap.domain.level}" }
            }
            div { class: "id-box-body",
                dl { class: "id-kv",
                    dt { "Domain" } dd { code { "{snap.domain.domain}" } }
                    dt { "Display name" } dd { "{snap.domain.display_name}" }
                    dt { "Domain UUID" } dd { code { "{snap.domain.uuid}" } }
                    dt { "Public Origin" } dd { code { "{origin}" } }
                }
                div { class: "row",
                    input { placeholder: "New display name…", value: "{domain_disp_in}", oninput: move |e| domain_disp_in.set(e.value()) }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "id-btn primary",
                                onclick: move |_| {
                                    let d = domain_disp_in().trim().to_owned();
                                    if d.is_empty() { return; }
                                    let client = c.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.update_domain_display_name(&client, d).await {
                                            Ok(r) => {
                                                domain_disp_in.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Update display name"
                            }
                        }
                    }
                }
            }
        }

        // PQ JWKS & Key-Rotation Inspector
        div { class: "id-box",
            div { class: "id-box-head",
                span {
                    Icon { name: "key".to_owned(), size: 15 }
                    "PQ JWKS & Key Rotation ({snap.jwks.keys.len()} keys)"
                }
                div { class: "id-chips",
                    Badge { label: format!("{primary_count} primary"), tone: StatusTone::Ok }
                    if verify_only_count > 0 {
                        Badge { label: format!("{verify_only_count} verify-only"), tone: StatusTone::Warn }
                    }
                    for alg in &snap.jwks.algorithms {
                        Badge { label: alg.clone(), tone: StatusTone::None }
                    }
                }
            }
            div { class: "id-box-body",
                dl { class: "id-kv",
                    dt { "Issuer" }
                    dd { span { class: "id-inline", code { "{issuer}" } CopyButton { text: issuer.clone(), title: "Copy issuer".to_owned() } } }
                    dt { "JWKS Endpoint" }
                    dd {
                        {
                            let jwks_ep = format!("{origin}/.well-known/servworks-pq-jwks.json");
                            rsx! {
                                span { class: "id-inline",
                                    code { "{jwks_ep}" }
                                    CopyButton { text: jwks_ep, title: "Copy JWKS URL".to_owned() }
                                }
                            }
                        }
                    }
                }
            }
            if snap.jwks.keys.is_empty() {
                EmptyState { icon: "key".to_owned(), title: "No JWKS keys published".to_owned() }
            } else {
                for k in &snap.jwks.keys {
                    {
                        let pk_preview = if k.public_key.len() > 56 {
                            format!("{}…{}", &k.public_key[..28], &k.public_key[k.public_key.len() - 16..])
                        } else {
                            k.public_key.clone()
                        };
                        rsx! {
                            div { class: "id-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        span { class: "id-inline",
                                            code { class: "id-mono", "{k.kid}" }
                                            CopyButton { text: k.kid.clone(), title: "Copy kid".to_owned() }
                                        }
                                        Badge { label: k.alg.clone(), tone: StatusTone::None }
                                        if k.active {
                                            Badge { label: "Primary signer", tone: StatusTone::Ok }
                                        } else {
                                            Badge { label: "Verify-only rotation", tone: StatusTone::Warn }
                                        }
                                    }
                                    if !k.public_key.is_empty() {
                                        div { class: "id-row-sub",
                                            code { class: "id-mono", "{pk_preview}" }
                                            CopyButton { text: k.public_key.clone(), title: "Copy full public key".to_owned() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "id-box-body",
                details { class: "id-details",
                    summary { "Sibling Service [auth.token] TOML Snippet" }
                    div { class: "id-code-box",
                        pre { class: "id-mono", "{toml_snippet}" }
                        CopyButton { text: toml_snippet, title: "Copy TOML snippet".to_owned() }
                    }
                }
                if !snap.jwks.raw_json.is_empty() {
                    details { class: "id-details",
                        summary { "Raw /.well-known/servworks-pq-jwks.json" }
                        div { class: "id-code-box",
                            pre { class: "id-mono", "{snap.jwks.raw_json}" }
                            CopyButton { text: snap.jwks.raw_json.clone(), title: "Copy raw JWKS JSON".to_owned() }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PqTokensPanel(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    initial_open_drawer: bool,
    on_inspect: EventHandler<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut show_drawer = use_signal(move || initial_open_drawer);
    let mut tok_q = use_signal(String::new);
    let mut tok_status = use_signal(|| "all".to_owned());

    // Mint form fields
    let mut tok_sub = use_signal(String::new);
    let mut tok_name = use_signal(String::new);
    let mut tok_alg = use_signal(|| "ML-DSA-65".to_owned());
    let mut tok_ttl_preset = use_signal(|| "24h".to_owned());
    let mut tok_ttl_custom = use_signal(|| "12h".to_owned());
    let mut tok_auds = use_signal(|| vec!["gate".to_owned()]);
    let mut tok_admin = use_signal(|| false);
    let mut tok_claims_raw = use_signal(String::new);

    // External JTI tombstone revocation
    let mut ext_jti = use_signal(String::new);

    let now = page_now_secs();
    let q = tok_q().trim().to_lowercase();
    let sf = tok_status();
    let shown: Vec<_> = snap
        .tokens
        .iter()
        .filter(|t| {
            let st_ok = match sf.as_str() {
                "active" => !t.is_revoked(),
                "revoked" => t.is_revoked(),
                _ => true,
            };
            st_ok
                && (q.is_empty()
                    || t.sub.to_lowercase().contains(&q)
                    || t.jti.to_lowercase().contains(&q)
                    || t.name.as_deref().unwrap_or("").to_lowercase().contains(&q)
                    || t.audiences.iter().any(|a| a.to_lowercase().contains(&q)))
        })
        .collect();

    let created_banner = store.read().last_created_token.clone();

    rsx! {
        if let Some(created) = created_banner {
            div { class: "id-secret-banner",
                div { b { "Minted PQ token for {created.sub} ({created.alg}) — copy now:" } }
                div { class: "id-secret-line",
                    code { "{created.token}" }
                    div { class: "id-actions",
                        CopyButton { text: created.token.clone(), title: "Copy PQ token".to_owned() }
                        button {
                            r#type: "button",
                            class: "id-btn primary",
                            onclick: move |_| on_inspect.call(created.token.clone()),
                            Icon { name: "search".to_owned(), size: 13 }
                            span { "Inspect" }
                        }
                        button {
                            r#type: "button",
                            class: "id-btn",
                            onclick: move |_| store.write().last_created_token = None,
                            "Dismiss"
                        }
                    }
                }
            }
        }

        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "key".to_owned(), size: 18 }
                span { "PQ JWS Tokens ({shown.len()})" }
            }
            div { class: "id-actions",
                input { placeholder: "Search subject, label, JTI, audience…", value: "{tok_q}", oninput: move |e| tok_q.set(e.value()) }
                div { class: "seg",
                    for (id, lbl) in [("all", "All"), ("active", "Active"), ("revoked", "Revoked")] {
                        button {
                            r#type: "button",
                            class: if tok_status() == id { "on" } else { "" },
                            onclick: move |_| tok_status.set(id.to_owned()),
                            "{lbl}"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "id-btn primary",
                    onclick: move |_| show_drawer.set(!show_drawer()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "Mint PQ token" }
                }
            }
        }

        if show_drawer() {
            div { class: "id-drawer",
                div { class: "id-drawer-head",
                    span { "Mint Post-Quantum JWS Token" }
                    button { r#type: "button", class: "iconbtn", aria_label: "Close form", onclick: move |_| show_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } }
                }
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Subject (person or freeform)" }
                            input {
                                list: "gate-token-subjects",
                                placeholder: "bresilla",
                                value: "{tok_sub}",
                                oninput: move |e| tok_sub.set(e.value()),
                            }
                            datalist { id: "gate-token-subjects",
                                for p in &snap.persons { option { value: "{p.name}" } }
                                for sa in &snap.service_accounts { option { value: "{sa.name}" } }
                            }
                        }
                        div { class: "id-field",
                            label { "Token label" }
                            input { placeholder: "cli-session", value: "{tok_name}", oninput: move |e| tok_name.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "Signing algorithm" }
                            div { class: "seg",
                                for alg in ["ML-DSA-65", "HS512"] {
                                    button {
                                        r#type: "button",
                                        class: if tok_alg() == alg { "on" } else { "" },
                                        onclick: move |_| tok_alg.set(alg.to_owned()),
                                        "{alg}"
                                    }
                                }
                            }
                        }
                        div { class: "id-field",
                            label { "TTL" }
                            div { class: "row",
                                div { class: "seg",
                                    for p in ["1h", "24h", "7d", "30d", "custom"] {
                                        button {
                                            r#type: "button",
                                            class: if tok_ttl_preset() == p { "on" } else { "" },
                                            onclick: move |_| tok_ttl_preset.set(p.to_owned()),
                                            "{p}"
                                        }
                                    }
                                }
                                if tok_ttl_preset() == "custom" {
                                    input {
                                        style: "max-width:120px",
                                        placeholder: "e.g. 6h or 900s",
                                        value: "{tok_ttl_custom}",
                                        oninput: move |e| tok_ttl_custom.set(e.value()),
                                    }
                                }
                            }
                        }
                        div { class: "id-field span2",
                            label { "Audiences" }
                            div { class: "id-chips",
                                for aud in SERVWORKS_AUDIENCES {
                                    {
                                        let active = tok_auds().iter().any(|a| a == aud);
                                        let a_str = aud.to_owned();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: if active { "fpill on" } else { "fpill" },
                                                onclick: move |_| {
                                                    let mut cur = tok_auds();
                                                    if let Some(pos) = cur.iter().position(|x| x == &a_str) {
                                                        cur.remove(pos);
                                                    } else {
                                                        cur.push(a_str.clone());
                                                    }
                                                    tok_auds.set(cur);
                                                },
                                                "{aud}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "id-field span2",
                            label { "Servworks claims JSON (optional)" }
                            textarea {
                                rows: "3",
                                class: "id-mono",
                                placeholder: "{TOKEN_CLAIMS_PLACEHOLDER}",
                                value: "{tok_claims_raw}",
                                oninput: move |e| tok_claims_raw.set(e.value()),
                            }
                        }
                    }
                    label { class: "choice",
                        input { r#type: "checkbox", checked: tok_admin(), onchange: move |_| tok_admin.set(!tok_admin()) }
                        b { "Grant admin claim (`claims.admin = true`)" }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let ttl_secs = match tok_ttl_preset().as_str() {
                                            "1h" => Ok(3600u64),
                                            "24h" => Ok(86_400),
                                            "7d" => Ok(604_800),
                                            "30d" => Ok(2_592_000),
                                            _ => {
                                                let raw = tok_ttl_custom().trim().to_owned();
                                                raw.parse::<u64>().map_err(|_| ()).or_else(|_| parse_ttl(&raw).map_err(|_| ()))
                                            }
                                        };
                                        let Ok(ttl_seconds) = ttl_secs else {
                                            on_flash.call(Flash::error("Invalid custom TTL (use e.g. 30m, 12h, 7d, or seconds)"));
                                            return;
                                        };
                                        let raw_claims = tok_claims_raw().trim().to_owned();
                                        let claims = if raw_claims.is_empty() {
                                            serde_json::json!({})
                                        } else {
                                            match serde_json::from_str::<serde_json::Value>(&raw_claims) {
                                                Ok(v) if v.is_object() => v,
                                                Ok(_) => {
                                                    on_flash.call(Flash::error("Claims JSON must be an object"));
                                                    return;
                                                }
                                                Err(e) => {
                                                    on_flash.call(Flash::error(format!("Invalid claims JSON: {e}")));
                                                    return;
                                                }
                                            }
                                        };
                                        let req = CreateGateTokenReq {
                                            sub: tok_sub().trim().to_owned(),
                                            name: Some(tok_name().trim().to_owned()).filter(|s| !s.is_empty()),
                                            ttl_seconds: Some(ttl_seconds),
                                            alg: Some(tok_alg()),
                                            audiences: tok_auds(),
                                            admin: tok_admin(),
                                            claims,
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_token(&client, req).await {
                                                Ok(_) => {
                                                    tok_sub.set(String::new());
                                                    tok_name.set(String::new());
                                                    tok_admin.set(false);
                                                    tok_claims_raw.set(String::new());
                                                    show_drawer.set(false);
                                                    on_flash.call(Flash::success("PQ token minted"));
                                                }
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

        // Revoke external JTI tombstone mini-form
        div { class: "id-box",
            div { class: "id-box-head",
                span { Icon { name: "webhook".to_owned(), size: 15 } "Revoke External JTI (Tombstone + Webhook Fan-Out)" }
            }
            div { class: "id-box-body",
                div { class: "row",
                    input {
                        placeholder: "Paste any JTI to tombstone & fan out to bank, cast, silo, veco, warp…",
                        value: "{ext_jti}",
                        oninput: move |e| ext_jti.set(e.value()),
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            ConfirmButton {
                                label: "Revoke JTI".to_owned(),
                                on_confirm: move |_| {
                                    let jti = ext_jti().trim().to_owned();
                                    if jti.is_empty() {
                                        on_flash.call(Flash::error("Enter a JTI to revoke"));
                                        return;
                                    }
                                    let client = c.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.revoke_token(&client, &jti).await {
                                            Ok(r) => {
                                                ext_jti.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                            }
                        }
                    }
                }
            }
        }

        // Full PQ Tokens Table
        div { class: "id-box",
            if shown.is_empty() {
                EmptyState { icon: "key".to_owned(), title: "No matching PQ tokens".to_owned() }
            } else {
                div { class: "id-table-wrap",
                    table { class: "id-table record-table",
                        thead {
                            tr {
                                th { "Subject / Label" }
                                th { "Algorithm" }
                                th { "Audiences" }
                                th { "Created" }
                                th { "Expires" }
                                th { "Status" }
                                th { "JTI" }
                                th { "" }
                            }
                        }
                        tbody {
                            for t in shown {
                                {
                                    let jti = t.jti.clone();
                                    let c = transport.clone();
                                    let is_rev = t.is_revoked();
                                    let is_expired = now > 0 && t.expires_at > 0 && t.expires_at <= now;
                                    let is_protected = t.sub.eq_ignore_ascii_case("halo-ui");
                                    let short_jti = if t.jti.len() > 14 {
                                        format!("{}…", &t.jti[..14])
                                    } else {
                                        t.jti.clone()
                                    };
                                    rsx! {
                                        tr {
                                            td { "data-label": "Subject / Label",
                                                div { b { "{t.sub}" } }
                                                if let Some(n) = &t.name {
                                                    div { class: "mute", style: "font-size:var(--site-font-tiny)", "{n}" }
                                                }
                                            }
                                            td { "data-label": "Algorithm", Badge { label: t.alg.clone(), tone: StatusTone::Ok } }
                                            td { "data-label": "Audiences",
                                                div { class: "id-chips",
                                                    for aud in &t.audiences {
                                                        span { class: "id-chip", "{aud}" }
                                                    }
                                                }
                                            }
                                            td { "data-label": "Created", RelativeTime { ts: Some(t.created_at) } }
                                            td { "data-label": "Expires",
                                                RelativeTime { ts: Some(t.expires_at) }
                                                if is_expired && !is_rev {
                                                    span { style: "margin-left:6px", Badge { label: "expired", tone: StatusTone::Warn } }
                                                }
                                            }
                                            td { "data-label": "Status",
                                                if is_rev {
                                                    Badge { label: "revoked", tone: StatusTone::Fail }
                                                } else if is_protected {
                                                    Badge { label: "protected", tone: StatusTone::Warn }
                                                } else {
                                                    Badge { label: "active", tone: StatusTone::Ok }
                                                }
                                            }
                                            td { "data-label": "JTI",
                                                span { class: "id-inline",
                                                    code { class: "id-mono", title: "{t.jti}", "{short_jti}" }
                                                    CopyButton { text: t.jti.clone(), title: "Copy JTI".to_owned() }
                                                }
                                            }
                                            td { "data-label": "", style: "text-align:right",
                                                if !is_rev && !is_protected {
                                                    ConfirmButton {
                                                        label: "Revoke".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = jti.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.revoke_token(&client, &id).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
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

#[component]
pub(crate) fn TokenInspectorPanel(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    mut seed: Signal<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut raw_token = use_signal(String::new);
    let mut ex_audience = use_signal(|| "silo".to_owned());
    let mut ex_ttl = use_signal(|| "600".to_owned());
    let mut ex_alg = use_signal(String::new);
    let mut ex_claims = use_signal(String::new);

    // Sync seeded token (e.g. from Mint or Exchange) into the debugger textarea.
    let seeded_val = seed();
    if !seeded_val.is_empty() && raw_token() != seeded_val {
        raw_token.set(seeded_val);
        seed.set(String::new());
    }

    let now = page_now_secs();
    let input = raw_token();
    let decoded_res = if input.trim().is_empty() {
        None
    } else {
        Some(decode_compact_jws(&input))
    };

    let exchanged_banner = store.read().last_exchanged_token.clone();

    rsx! {
        div { class: "id-box",
            div { class: "id-box-head",
                span { Icon { name: "search".to_owned(), size: 15 } "Client-Side PQ JWS Debugger (Local Decode)" }
                if !input.trim().is_empty() {
                    button { r#type: "button", class: "id-btn ghost", onclick: move |_| raw_token.set(String::new()), "Clear" }
                }
            }
            div { class: "id-box-body",
                div { class: "id-field",
                    label { "Paste compact JWS (`header.payload.signature`, optional `Bearer ` prefix)" }
                    textarea {
                        rows: "3",
                        class: "id-mono",
                        placeholder: "eyJhbGciOiJNTC1EU0EtNjUiLCJ0eXAiOiJKV1QiLCJraWQiOiIuLi4ifQ.eyJzdWIiOiJhbGljZSJ9...",
                        value: "{raw_token}",
                        oninput: move |e| raw_token.set(e.value()),
                    }
                }
            }
        }

        if let Some(res) = decoded_res {
            match res {
                Err(err) => rsx! {
                    div { class: "flash fail", style: "margin-bottom:var(--s4)", "Could not decode JWS: {err}" }
                },
                Ok(dec) => {
                    let kid_status = dec.kid.as_deref().map(|kid| {
                        if let Some(k) = snap.jwks_keys.iter().find(|k| k.kid == kid) {
                            if k.active {
                                ("Known active key", StatusTone::Ok)
                            } else {
                                ("Verify-only rotation key", StatusTone::Warn)
                            }
                        } else {
                            ("Unknown kid", StatusTone::Warn)
                        }
                    });
                    let jti_revoked = dec.jti.as_deref().is_some_and(|jti| {
                        snap.revocations.iter().any(|r| r.jti == jti)
                            || snap.tokens.iter().any(|t| t.jti == jti && t.is_revoked())
                    });
                    let jti_known_active = !jti_revoked
                        && dec
                            .jti
                            .as_deref()
                            .is_some_and(|jti| snap.tokens.iter().any(|t| t.jti == jti && !t.is_revoked()));

                    let exp_countdown = dec.exp.map(|exp| {
                        if now <= 0 {
                            ("—".to_owned(), StatusTone::None)
                        } else if exp <= now {
                            (
                                format!("Expired {} ago", format_duration((now - exp) as u64)),
                                StatusTone::Fail,
                            )
                        } else {
                            let rem = (exp - now) as u64;
                            let tone = if rem < 300 { StatusTone::Warn } else { StatusTone::Ok };
                            (format!("Valid for {}", format_duration(rem)), tone)
                        }
                    });

                    let sw_pretty = dec
                        .servworks_claims
                        .as_ref()
                        .and_then(|v| serde_json::to_string_pretty(v).ok());
                    let hdr_pretty = serde_json::to_string_pretty(&dec.header).unwrap_or_default();
                    let pay_pretty = serde_json::to_string_pretty(&dec.payload).unwrap_or_default();

                    rsx! {
                        div { class: "id-grid-2", style: "margin-bottom:var(--s4)",
                            div { class: "id-box", style: "margin-bottom:0",
                                div { class: "id-box-head", span { "JWS Header" } Badge { label: dec.alg.clone(), tone: StatusTone::Ok } }
                                div { class: "id-box-body",
                                    dl { class: "id-kv",
                                        dt { "Algorithm" } dd { code { "{dec.alg}" } }
                                        dt { "Type" } dd { code { "{dec.typ.as_deref().unwrap_or(\"—\")}" } }
                                        dt { "Key ID (kid)" }
                                        dd {
                                            span { class: "id-inline",
                                                code { "{dec.kid.as_deref().unwrap_or(\"—\")}" }
                                                if let Some((lbl, tone)) = kid_status {
                                                    Badge { label: lbl, tone }
                                                }
                                            }
                                        }
                                        dt { "Signature" } dd { "{dec.sig_len_bytes} bytes" }
                                    }
                                }
                            }

                            div { class: "id-box", style: "margin-bottom:0",
                                div { class: "id-box-head",
                                    span { "Standard Claims" }
                                    if let Some((lbl, tone)) = exp_countdown {
                                        Badge { label: lbl, tone }
                                    }
                                }
                                div { class: "id-box-body",
                                    dl { class: "id-kv",
                                        dt { "Subject (sub)" } dd { b { "{dec.sub.as_deref().unwrap_or(\"—\")}" } }
                                        dt { "Issuer (iss)" } dd { code { "{dec.iss.as_deref().unwrap_or(\"—\")}" } }
                                        dt { "Audiences (aud)" }
                                        dd {
                                            div { class: "id-chips",
                                                if dec.audiences.is_empty() {
                                                    span { class: "mute", "—" }
                                                } else {
                                                    for a in &dec.audiences {
                                                        span { class: "id-chip", "{a}" }
                                                    }
                                                }
                                            }
                                        }
                                        dt { "Token ID (jti)" }
                                        dd {
                                            span { class: "id-inline",
                                                code { "{dec.jti.as_deref().unwrap_or(\"—\")}" }
                                                if let Some(jti) = &dec.jti {
                                                    CopyButton { text: jti.clone(), title: "Copy JTI".to_owned() }
                                                }
                                                if jti_revoked {
                                                    Badge { label: "REVOKED", tone: StatusTone::Fail }
                                                } else if jti_known_active {
                                                    Badge { label: "Active in Gate", tone: StatusTone::Ok }
                                                }
                                            }
                                        }
                                        dt { "Issued (iat)" } dd { RelativeTime { ts: dec.iat } }
                                        dt { "Not Before (nbf)" } dd { RelativeTime { ts: dec.nbf } }
                                        dt { "Expires (exp)" } dd { RelativeTime { ts: dec.exp } }
                                    }
                                }
                            }
                        }

                        div { class: "id-box",
                            div { class: "id-box-head",
                                span { "Servworks Claims (`https://jwt.servworks.dev/v1`)" }
                                if let Some(ref sw) = sw_pretty {
                                    CopyButton { text: sw.clone(), title: "Copy Servworks claims".to_owned() }
                                }
                            }
                            div { class: "id-box-body",
                                if let Some(ref sw) = sw_pretty {
                                    pre { class: "id-code-pre id-mono", "{sw}" }
                                } else {
                                    span { class: "mute", "No `https://jwt.servworks.dev/v1` namespace present in payload." }
                                }
                                details { class: "id-details",
                                    summary { "Raw Decoded Header & Payload JSON" }
                                    div { class: "id-grid-2", style: "margin-top:var(--s2)",
                                        pre { class: "id-code-pre id-mono", "{hdr_pretty}" }
                                        pre { class: "id-code-pre id-mono", "{pay_pretty}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // RFC 8693 Token Exchange / Attenuation
        if let Some(ex) = exchanged_banner {
            div { class: "id-secret-banner",
                div {
                    b { "Exchanged attenuated token for {ex.sub} → {ex.audiences.join(\", \")} ({ex.alg}, {ex.expires_in}s):" }
                }
                div { class: "id-secret-line",
                    code { "{ex.token}" }
                    div { class: "id-actions",
                        CopyButton { text: ex.token.clone(), title: "Copy attenuated token".to_owned() }
                        button {
                            r#type: "button",
                            class: "id-btn primary",
                            onclick: move |_| raw_token.set(ex.token.clone()),
                            Icon { name: "search".to_owned(), size: 13 }
                            span { "Inspect result" }
                        }
                        button {
                            r#type: "button",
                            class: "id-btn",
                            onclick: move |_| store.write().last_exchanged_token = None,
                            "Dismiss"
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            div { class: "id-box-head",
                span { Icon { name: "compare".to_owned(), size: 15 } "RFC 8693 Exchange / Attenuate Token" }
                span { class: "id-mono mute", "POST /api/v1/auth/token-exchange" }
            }
            div { class: "id-box-body",
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Target audience" }
                            select { value: "{ex_audience}", onchange: move |e| ex_audience.set(e.value()),
                                for aud in SERVWORKS_AUDIENCES {
                                    option { value: "{aud}", "{aud}" }
                                }
                            }
                        }
                        div { class: "id-field",
                            label { "TTL (seconds, max 3600)" }
                            div { class: "row",
                                div { class: "seg",
                                    for (secs, lbl) in [("300", "5m"), ("600", "10m"), ("1800", "30m"), ("3600", "1h")] {
                                        button {
                                            r#type: "button",
                                            class: if ex_ttl() == secs { "on" } else { "" },
                                            onclick: move |_| ex_ttl.set(secs.to_owned()),
                                            "{lbl}"
                                        }
                                    }
                                }
                                input {
                                    style: "max-width:100px",
                                    value: "{ex_ttl}",
                                    oninput: move |e| ex_ttl.set(e.value()),
                                }
                            }
                        }
                        div { class: "id-field",
                            label { "Signing algorithm override (optional)" }
                            select { value: "{ex_alg}", onchange: move |e| ex_alg.set(e.value()),
                                option { value: "", "Default (server)" }
                                option { value: "ML-DSA-65", "ML-DSA-65" }
                                option { value: "HS512", "HS512" }
                            }
                        }
                        div { class: "id-field span2",
                            label { "Optional attenuated claims JSON (must be a subset of subject token)" }
                            textarea {
                                rows: "2",
                                class: "id-mono",
                                placeholder: "{EXCHANGE_CLAIMS_PLACEHOLDER}",
                                value: "{ex_claims}",
                                oninput: move |e| ex_claims.set(e.value()),
                            }
                        }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let raw = raw_token();
                                        let trimmed = raw.trim();
                                        let subject_token = trimmed
                                            .strip_prefix("Bearer ")
                                            .or_else(|| trimmed.strip_prefix("bearer "))
                                            .unwrap_or(trimmed)
                                            .trim()
                                            .to_owned();
                                        if subject_token.is_empty() {
                                            on_flash.call(Flash::error("Paste a subject token in the debugger box above first"));
                                            return;
                                        }
                                        let ttl_seconds = ex_ttl().trim().parse::<u64>().ok().filter(|&v| v > 0);
                                        let raw_c = ex_claims().trim().to_owned();
                                        let claims = if raw_c.is_empty() {
                                            None
                                        } else {
                                            match serde_json::from_str::<serde_json::Value>(&raw_c) {
                                                Ok(v) if v.is_object() => Some(v),
                                                Ok(_) => {
                                                    on_flash.call(Flash::error("Attenuated claims must be a JSON object"));
                                                    return;
                                                }
                                                Err(e) => {
                                                    on_flash.call(Flash::error(format!("Invalid claims JSON: {e}")));
                                                    return;
                                                }
                                            }
                                        };
                                        let req = TokenExchangeReq {
                                            subject_token,
                                            audience: ex_audience().trim().to_owned(),
                                            ttl_seconds,
                                            alg: Some(ex_alg()).filter(|s| !s.is_empty()),
                                            claims,
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.exchange_token(&client, req).await {
                                                Ok(_) => on_flash.call(Flash::success("Attenuated token issued via RFC 8693")),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Exchange token"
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
fn RevocationsPanel(snap: GateSnapshot) -> Element {
    let mut rev_q = use_signal(String::new);
    let mut window = use_signal(|| "all".to_owned());

    let now = page_now_secs();
    let cutoff: Option<i64> = if now > 0 {
        match window().as_str() {
            "24h" => Some(now - 86_400),
            "7d" => Some(now - 7 * 86_400),
            "30d" => Some(now - 30 * 86_400),
            _ => None,
        }
    } else {
        None
    };

    let q = rev_q().trim().to_lowercase();
    let shown: Vec<_> = snap
        .revocations
        .iter()
        .filter(|r| {
            cutoff.is_none_or(|c| r.revoked_at >= c)
                && (q.is_empty()
                    || r.jti.to_lowercase().contains(&q)
                    || r.sub.as_deref().unwrap_or("").to_lowercase().contains(&q))
        })
        .collect();

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "history".to_owned(), size: 18 }
                span { "Revocations Timeline ({shown.len()})" }
            }
            div { class: "id-actions",
                input { placeholder: "Search JTI or subject…", value: "{rev_q}", oninput: move |e| rev_q.set(e.value()) }
                div { class: "seg",
                    for (id, lbl) in [("24h", "24h"), ("7d", "7d"), ("30d", "30d"), ("all", "All")] {
                        button {
                            r#type: "button",
                            class: if window() == id { "on" } else { "" },
                            onclick: move |_| window.set(id.to_owned()),
                            "{lbl}"
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            if shown.is_empty() {
                EmptyState {
                    icon: "history".to_owned(),
                    title: "No revocations in this window".to_owned(),
                    hint: "Revoked token JTIs and external tombstones appear here.".to_owned(),
                }
            } else {
                div { class: "id-table-wrap",
                    table { class: "id-table record-table",
                        thead {
                            tr {
                                th { "JTI" }
                                th { "Subject" }
                                th { "Revoked" }
                                th { "Original Expiry" }
                                th { "State" }
                            }
                        }
                        tbody {
                            for r in shown {
                                {
                                    let (state_lbl, state_tone) = match r.expires_at {
                                        None => ("External tombstone", StatusTone::Fail),
                                        Some(exp) if now > 0 && exp <= now => ("Expired", StatusTone::None),
                                        Some(_) => ("Active revocation", StatusTone::Warn),
                                    };
                                    rsx! {
                                        tr {
                                            td { "data-label": "JTI",
                                                span { class: "id-inline",
                                                    code { class: "id-mono", "{r.jti}" }
                                                    CopyButton { text: r.jti.clone(), title: "Copy JTI".to_owned() }
                                                }
                                            }
                                            td { "data-label": "Subject", b { "{r.sub.as_deref().unwrap_or(\"unknown\")}" } }
                                            td { "data-label": "Revoked", RelativeTime { ts: Some(r.revoked_at) } }
                                            td { "data-label": "Original Expiry",
                                                if let Some(exp) = r.expires_at {
                                                    RelativeTime { ts: Some(exp) }
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            td { "data-label": "State", Badge { label: state_lbl, tone: state_tone } }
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

fn summarize_claims_services(claims: &serde_json::Value) -> Vec<String> {
    let Some(obj) = claims.as_object() else {
        return Vec::new();
    };
    obj.iter()
        .filter(|(k, v)| {
            *k != "admin" && !v.is_null() && !v.as_object().is_some_and(serde_json::Map::is_empty)
        })
        .map(|(k, _)| k.clone())
        .collect()
}

#[component]
fn PoliciesPanel(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut show_drawer = use_signal(|| false);
    let mut pol_group = use_signal(String::new);
    let mut pol_desc = use_signal(String::new);
    let mut pol_admin = use_signal(|| false);
    let mut pol_auds = use_signal(Vec::<String>::new);
    let mut pol_claims_raw = use_signal(|| "{}".to_owned());

    let mut load_policy = move |pol: &GateGroupPolicy| {
        pol_group.set(pol.group.clone());
        pol_desc.set(pol.description.clone());
        pol_admin.set(pol.admin);
        pol_auds.set(pol.audiences.clone());
        pol_claims_raw
            .set(serde_json::to_string_pretty(&pol.claims).unwrap_or_else(|_| "{}".to_owned()));
        show_drawer.set(true);
    };

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "lock".to_owned(), size: 18 }
                span { "Group Policies ({snap.policies.len()})" }
            }
            button {
                r#type: "button",
                class: "id-btn primary",
                onclick: move |_| {
                    pol_group.set(String::new());
                    pol_desc.set(String::new());
                    pol_admin.set(false);
                    pol_auds.set(Vec::new());
                    pol_claims_raw.set("{}".to_owned());
                    show_drawer.set(!show_drawer());
                },
                Icon { name: "plus".to_owned(), size: 14 }
                span { "Upsert policy" }
            }
        }

        if show_drawer() {
            div { class: "id-drawer",
                div { class: "id-drawer-head",
                    span { "Group Authorization Policy" }
                    button { r#type: "button", class: "iconbtn", aria_label: "Close form", onclick: move |_| show_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } }
                }
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Group" }
                            input {
                                list: "gate-policy-groups",
                                placeholder: "developers",
                                value: "{pol_group}",
                                oninput: move |e| pol_group.set(e.value()),
                            }
                            datalist { id: "gate-policy-groups",
                                for g in &snap.groups { option { value: "{g.name}" } }
                            }
                        }
                        div { class: "id-field",
                            label { "Description" }
                            input { placeholder: "Read/write access to caches & repos", value: "{pol_desc}", oninput: move |e| pol_desc.set(e.value()) }
                        }
                        div { class: "id-field span2",
                            label { "Permitted Audiences" }
                            div { class: "id-chips",
                                for aud in SERVWORKS_AUDIENCES {
                                    {
                                        let active = pol_auds().iter().any(|a| a == aud);
                                        let a_str = aud.to_owned();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: if active { "fpill on" } else { "fpill" },
                                                onclick: move |_| {
                                                    let mut cur = pol_auds();
                                                    if let Some(pos) = cur.iter().position(|x| x == &a_str) {
                                                        cur.remove(pos);
                                                    } else {
                                                        cur.push(a_str.clone());
                                                    }
                                                    pol_auds.set(cur);
                                                },
                                                "{aud}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "id-field span2",
                            label { "Servworks Claims JSON" }
                            textarea {
                                rows: "5",
                                class: "id-mono",
                                value: "{pol_claims_raw}",
                                oninput: move |e| pol_claims_raw.set(e.value()),
                            }
                        }
                    }
                    label { class: "choice",
                        input { r#type: "checkbox", checked: pol_admin(), onchange: move |_| pol_admin.set(!pol_admin()) }
                        b { "Admin privileges" }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let raw = pol_claims_raw().trim().to_owned();
                                        let claims = if raw.is_empty() {
                                            serde_json::json!({})
                                        } else {
                                            match serde_json::from_str::<serde_json::Value>(&raw) {
                                                Ok(v) if v.is_object() => v,
                                                Ok(_) => {
                                                    on_flash.call(Flash::error("Policy claims must be a JSON object"));
                                                    return;
                                                }
                                                Err(e) => {
                                                    on_flash.call(Flash::error(format!("Invalid claims JSON: {e}")));
                                                    return;
                                                }
                                            }
                                        };
                                        let req = UpsertPolicyReq {
                                            group: pol_group().trim().to_owned(),
                                            description: pol_desc().trim().to_owned(),
                                            admin: pol_admin(),
                                            audiences: pol_auds(),
                                            claims,
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.upsert_policy(&client, req).await {
                                                Ok(r) => {
                                                    show_drawer.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Save policy"
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            if snap.policies.is_empty() {
                EmptyState { icon: "lock".to_owned(), title: "No group policies configured".to_owned() }
            } else {
                for pol in &snap.policies {
                    {
                        let pol_clone = pol.clone();
                        let g = pol.group.clone();
                        let c = transport.clone();
                        let claim_svcs = summarize_claims_services(&pol.claims);
                        rsx! {
                            div { class: "id-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        b { "{pol.group}" }
                                        if pol.admin { Badge { label: "admin", tone: StatusTone::Warn } }
                                        for aud in &pol.audiences {
                                            span { class: "id-chip", "{aud}" }
                                        }
                                        for svc in &claim_svcs {
                                            Badge { label: format!("claims:{svc}"), tone: StatusTone::Ok }
                                        }
                                    }
                                    div { class: "id-row-sub",
                                        if !pol.description.is_empty() { span { "{pol.description}" } }
                                        if pol.updated_at > 0 {
                                            span { "· updated " RelativeTime { ts: Some(pol.updated_at) } }
                                        }
                                    }
                                }
                                div { class: "id-row-side",
                                    button {
                                        r#type: "button",
                                        class: "id-btn",
                                        onclick: move |_| load_policy(&pol_clone),
                                        Icon { name: "edit".to_owned(), size: 13 }
                                        span { "Edit" }
                                    }
                                    ConfirmButton {
                                        label: "Delete".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c.clone();
                                            let grp = g.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.delete_policy(&client, &grp).await {
                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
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
fn RecycleBinPanel(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    on_flash: EventHandler<Flash>,
) -> Element {
    rsx! {
        div { class: "id-box",
            div { class: "id-box-head", span { "Recycle Bin ({snap.recycle_bin.len()})" } }
            if snap.recycle_bin.is_empty() {
                EmptyState { icon: "trash".to_owned(), title: "Recycle bin is empty".to_owned() }
            } else {
                for obj in &snap.recycle_bin {
                    {
                        let nm = obj.name.clone();
                        let c = transport.clone();
                        rsx! {
                            div { class: "id-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        b { "{obj.name}" }
                                        for cls in &obj.classes {
                                            Badge { label: cls.clone(), tone: StatusTone::None }
                                        }
                                    }
                                    div { class: "id-row-sub", span { class: "id-mono", "{obj.uuid}" } }
                                }
                                button {
                                    r#type: "button",
                                    class: "id-btn",
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let n = nm.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.revive_object(&client, n).await {
                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Revive"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

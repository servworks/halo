//! Admin / Ops page: System & Orgs, Users & Roles, API Keys, Audit Logs & HMAC verification.

use super::{IssuedBanner, split_csv};
use crate::protocol::{
    AddRoleReq, CreateApiKeyReq, CreateOrgReq, InviteUserReq, MintedWarpToken, WarpSnapshot,
    fmt_when, short_id,
};
use crate::state::WarpStore;
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, Icon, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

#[component]
pub fn OpsView(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    initial_tab: String,
    minted: Option<MintedWarpToken>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tab = use_signal(move || {
        if initial_tab.is_empty() {
            "system".to_owned()
        } else {
            initial_tab.clone()
        }
    });

    let default_org = snap
        .organizations
        .first()
        .map(|o| o.slug.clone())
        .unwrap_or_default();

    // System / Org forms
    let mut verify_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut org_name = use_signal(String::new);
    let mut org_slug = use_signal(String::new);
    let mut org_quick = use_signal(|| true);

    // Users & Roles forms
    let mut usr_name = use_signal(String::new);
    let mut usr_email = use_signal(String::new);
    let mut usr_role = use_signal(|| "operator".to_owned());
    let mut role_drafts = use_signal(BTreeMap::<String, String>::new);

    let mut role_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut role_name = use_signal(String::new);
    let mut role_pos = use_signal(|| "250".to_owned());
    let mut role_perms = use_signal(|| "device:read,audit:read".to_owned());

    // API Keys form
    let mut key_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut key_name = use_signal(String::new);
    let mut key_scopes = use_signal(|| "network:read,token:create".to_owned());
    let mut key_ttl = use_signal(|| "90".to_owned());

    // Audit Logs search, drawer, and PQ token tombstone revocation
    let mut log_query = use_signal(String::new);
    let mut expanded_audit = use_signal(|| Option::<u64>::None);
    let mut revoke_jti = use_signal(String::new);

    let active_keys = snap
        .api_keys
        .iter()
        .filter(|k| k.revoked_at.is_none())
        .count();
    let active_pq_tokens = snap.auth_tokens.iter().filter(|t| !t.revoked).count();
    let cur_tab = tab();
    let audit_verify = store.read().audit_verify.clone();
    let last_audit_ok = audit_verify
        .as_ref()
        .map(|v| v.ok)
        .unwrap_or(snap.ops.last_audit_ok);
    let last_audit_events = audit_verify
        .as_ref()
        .map(|v| v.events_verified)
        .unwrap_or(snap.ops.last_audit_events);

    let tabs = vec![
        BandTab {
            id: "system".to_owned(),
            label: "System".to_owned(),
            icon: "settings".to_owned(),
            count: Some(snap.organizations.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "system",
        },
        BandTab {
            id: "users".to_owned(),
            label: "Users & Roles".to_owned(),
            icon: "user".to_owned(),
            count: Some(snap.users.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "users",
        },
        BandTab {
            id: "keys".to_owned(),
            label: "API Keys".to_owned(),
            icon: "key".to_owned(),
            count: Some(active_keys.to_string()),
            tone: StatusTone::None,
            active: cur_tab == "keys",
        },
        BandTab {
            id: "tokens".to_owned(),
            label: "PQ Tokens".to_owned(),
            icon: "private".to_owned(),
            count: Some(active_pq_tokens.to_string()),
            tone: StatusTone::None,
            active: cur_tab == "tokens",
        },
        BandTab {
            id: "logs".to_owned(),
            label: "Audit Logs".to_owned(),
            icon: "history".to_owned(),
            count: Some(snap.audit_logs.len().to_string()),
            tone: if last_audit_ok {
                StatusTone::None
            } else {
                StatusTone::Fail
            },
            active: cur_tab == "logs",
        },
    ];

    let role_names: Vec<String> = if snap.roles.is_empty() {
        vec![
            "owner".to_owned(),
            "operator".to_owned(),
            "viewer".to_owned(),
        ]
    } else {
        snap.roles.iter().map(|r| r.name.clone()).collect()
    };

    rsx! {
        PageBand {
            title: "Admin".to_owned(),
            icon: "settings".to_owned(),
            summary: Some(rsx! {
                span { "{snap.organizations.len()} org(s) · {snap.users.len()} users · {active_keys} API keys · {snap.ops.migrations_applied}/{snap.ops.migrations_total} migrations" }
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

        if cur_tab == "system" {
            if snap.ops.live_health.is_some() || snap.ops.live_metrics.is_some() {
                {
                    let lh = snap.ops.live_health.clone().unwrap_or_default();
                    let lm = snap.ops.live_metrics.clone().unwrap_or_default();
                    let ws_count = if lm.scraped && lm.ws_connected > 0 {
                        lm.ws_connected
                    } else {
                        lh.ws_connections
                    };
                    let healthy = lh.ready || lh.status == "ok" || lh.status == "healthy";
                    rsx! {
                        div { class: "kpis",
                            div { class: "kpi",
                                span { class: "label", "Live Control Health" }
                                span { class: "val",
                                    Badge {
                                        label: if healthy { "healthy" } else { "degraded" },
                                        tone: if healthy { StatusTone::Ok } else { StatusTone::Warn }
                                    }
                                    if !lh.version.is_empty() {
                                        span { class: "sub", "{lh.version}" }
                                    }
                                }
                                span { class: "sub",
                                    "DB: " {if lh.db_ok { "ok" } else { "check" }}
                                    " · LISTEN: " {if lh.listen_connected { "connected" } else { "polling" }}
                                }
                            }
                            div { class: "kpi",
                                span { class: "label", "WebSocket Hub" }
                                span { class: "val", "{ws_count}" }
                                span { class: "sub", "active agent/edge WS · {lm.devices_online} online" }
                            }
                            div { class: "kpi",
                                span { class: "label", "HTTP Requests" }
                                span { class: "val", "{lm.http_requests_total}" }
                                span { class: "sub", if lm.scraped { "live Prometheus scrape" } else { "metrics endpoint idle" } }
                            }
                            div { class: "kpi",
                                span { class: "label", "Auth Failures" }
                                span { class: "val",
                                    "{lm.auth_failures_total} "
                                    Badge {
                                        label: if lm.auth_failures_total == 0 { "clean" } else { "watch" },
                                        tone: if lm.auth_failures_total == 0 { StatusTone::Ok } else { StatusTone::Warn }
                                    }
                                }
                                span { class: "sub", "warp_auth_failures_total" }
                            }
                        }
                    }
                }
            }

            div { class: "cols",
                div {
                    section { class: "set",
                        h3 { "Control Plane & Database" }
                        div {
                            dl { class: "kv",
                                dt { "Control URL" } dd { code { "{snap.ops.control_url}" } }
                                dt { "Edge Domain" } dd { code { "*.{snap.ops.edge_domain}" } }
                                dt { "Health" }
                                dd {
                                    Badge {
                                        label: if snap.ops.readyz.status.is_empty() { "unknown".to_owned() } else { snap.ops.readyz.status.clone() },
                                        tone: if snap.ops.readyz.status == "ready" || snap.ops.readyz.status == "ok" { StatusTone::Ok } else { StatusTone::Warn }
                                    }
                                }
                                dt { "Migrations" }
                                dd { Badge { label: format!("{}/{} applied", snap.ops.migrations_applied, snap.ops.migrations_total), tone: StatusTone::Ok } }
                                dt { "Posture Mode" }
                                dd {
                                    Badge {
                                        label: snap.ops.posture_enforcement.clone(),
                                        tone: if snap.ops.posture_enforcement == "enforce" { StatusTone::Fail } else { StatusTone::Warn }
                                    }
                                }
                                dt { "Audit Chain" }
                                dd {
                                    if last_audit_ok {
                                        Badge { label: format!("intact ({last_audit_events} events)"), tone: StatusTone::Ok }
                                    } else {
                                        Badge { label: "broken", tone: StatusTone::Fail }
                                    }
                                }
                            }
                            div { class: "inline-actions", style: "margin-top: var(--s4);",
                                button {
                                    r#type: "button",
                                    class: "small",
                                    onclick: {
                                        let c = transport.clone();
                                        move |_| {
                                            let client = c.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.run_migrations(&client).await {
                                                    Ok(r) => on_flash.call(Flash::success(format!(
                                                        "Migrations complete: {} applied, {} skipped",
                                                        r.applied.len(),
                                                        r.skipped.len()
                                                    ))),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        }
                                    },
                                    "Run DB migrations"
                                }
                                button {
                                    r#type: "button",
                                    class: "ghost small",
                                    onclick: {
                                        let c = transport.clone();
                                        move |_| {
                                            let client = c.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.generate_keys(&client).await {
                                                    Ok(_) => on_flash.call(Flash::success("Generated new deployment secrets")),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        }
                                    },
                                    "Generate deployment secrets"
                                }
                                form {
                                    class: "inline",
                                    onsubmit: {
                                        let c = transport.clone();
                                        let fb_org = snap.organizations.first().map(|o| o.slug.clone());
                                        move |ev: FormEvent| {
                                            ev.prevent_default();
                                            let client = c.clone();
                                            let o = if verify_org().is_empty() { fb_org.clone() } else { Some(verify_org()) };
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.verify_audit(&client, o).await {
                                                    Ok(r) => {
                                                        if r.ok {
                                                            on_flash.call(Flash::success(format!(
                                                                "Audit chain verified for {} ({} events)",
                                                                r.org, r.events_verified
                                                            )));
                                                        } else {
                                                            on_flash.call(Flash::error(r.message));
                                                        }
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        }
                                    },
                                    select { value: "{verify_org}", onchange: move |e| verify_org.set(e.value()),
                                        for o in &snap.organizations {
                                            option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                        }
                                    }
                                    button { r#type: "submit", class: "ghost small", "Verify audit chain" }
                                }
                            }
                        }
                    }
                }

                div { class: "side",
                    div { class: "box",
                        div { class: "bh",
                            Icon { name: "download".to_owned(), size: 15 }
                            b { "Exports" }
                        }
                        div { class: "bb",
                            p { class: "mute", "Download generated inventory and config files from both managed and P2P meshes." }
                            div { class: "inline-actions",
                                a { class: "btn small", href: "/bff/v1/warp/export/snapshot.json", download: "warp-snapshot.json",
                                    Icon { name: "download".to_owned(), size: 14 }
                                    "Snapshot JSON"
                                }
                                a { class: "btn ghost small", href: "/bff/v1/warp/export/hosts", download: "warp-hosts.txt",
                                    Icon { name: "download".to_owned(), size: 14 }
                                    "/etc/hosts"
                                }
                                a { class: "btn ghost small", href: "/bff/v1/warp/export/ssh-config", download: "warp-ssh-config",
                                    Icon { name: "download".to_owned(), size: 14 }
                                    "SSH Config"
                                }
                                a { class: "btn ghost small", href: "/bff/v1/warp/export/audit.ndjson", download: "warp-audit.ndjson",
                                    Icon { name: "download".to_owned(), size: 14 }
                                    "Audit NDJSON"
                                }
                            }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Organizations ({snap.organizations.len()})" }
                div {
                    details { class: "reveal",
                        summary {
                            Icon { name: "plus".to_owned(), size: 15 }
                            "New organization"
                        }
                        div { class: "panel",
                            form {
                                class: "stack",
                                onsubmit: {
                                    let c = transport.clone();
                                    move |ev: FormEvent| {
                                        ev.prevent_default();
                                        let client = c.clone();
                                        let req = CreateOrgReq {
                                            name: org_name(),
                                            slug: org_slug(),
                                            quick_enroll: org_quick(),
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_org(&client, req).await {
                                                Ok(r) => {
                                                    org_name.set(String::new());
                                                    org_slug.set(String::new());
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
                                    input { required: true, placeholder: "Studio", value: "{org_name}", oninput: move |e| org_name.set(e.value()) }
                                    label { "slug" }
                                    input { required: true, placeholder: "studio", value: "{org_slug}", oninput: move |e| org_slug.set(e.value()) }
                                }
                                div { class: "options",
                                    label { class: "choice",
                                        input { r#type: "checkbox", checked: org_quick(), onchange: move |e| org_quick.set(e.checked()) }
                                        b { "Quick enroll" }
                                        span { "allow devices to join into the pending approval queue" }
                                    }
                                }
                                div { class: "actions", button { r#type: "submit", "Create organization" } }
                            }
                        }
                    }

                    if snap.organizations.is_empty() {
                        div { class: "empty", "No organizations configured." }
                    } else {
                        table {
                            thead { tr { th { "organization" } th { "quick enroll" } th { class: "num", "networks" } th { class: "num", "devices" } th { "snapshot" } th { "" } } }
                            tbody {
                                for o in &snap.organizations {
                                    {
                                        let nets = snap.networks.iter().filter(|n| n.organization_id == o.id).count();
                                        let devs = snap.devices.iter().filter(|d| d.organization_id == o.id).count();
                                        let oid = o.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { b { "{o.name}" } span { class: "sub", code { "{o.slug}" } } }
                                                td { Badge { label: if o.quick_enroll_enabled { "enabled" } else { "disabled" }, tone: if o.quick_enroll_enabled { StatusTone::Ok } else { StatusTone::None } } }
                                                td { class: "num", "{nets}" }
                                                td { class: "num", "{devs}" }
                                                td { "v{o.snapshot_version}" }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = oid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_org(&client, &id).await {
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

        if cur_tab == "users" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Invite user"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let req = InviteUserReq {
                                        name: usr_name(),
                                        email: usr_email(),
                                        role: usr_role(),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.invite_user(&client, req).await {
                                            Ok(r) => {
                                                usr_name.set(String::new());
                                                usr_email.set(String::new());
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
                                input { required: true, placeholder: "Alice", value: "{usr_name}", oninput: move |e| usr_name.set(e.value()) }
                                label { "email" }
                                input { r#type: "email", required: true, placeholder: "alice@bresilla.com", value: "{usr_email}", oninput: move |e| usr_email.set(e.value()) }
                                label { "role" }
                                select { value: "{usr_role}", onchange: move |e| usr_role.set(e.value()),
                                    for rn in &role_names {
                                        option { value: "{rn}", "{rn}" }
                                    }
                                }
                            }
                            div { class: "actions", button { r#type: "submit", "Invite user" } }
                        }
                    }
                }

                details { class: "reveal ghost",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add custom role"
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
                                    let o = if role_org().is_empty() { fb_org.clone() } else { role_org() };
                                    let req = AddRoleReq {
                                        org: o,
                                        name: role_name(),
                                        position: role_pos().parse().unwrap_or(250),
                                        permissions: split_csv(&role_perms()),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_role(&client, req).await {
                                            Ok(r) => {
                                                role_name.set(String::new());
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
                                select { value: "{role_org}", onchange: move |e| role_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "role name" }
                                input { required: true, placeholder: "auditor", value: "{role_name}", oninput: move |e| role_name.set(e.value()) }
                                label { "position" }
                                input { r#type: "number", min: "1", max: "999", value: "{role_pos}", oninput: move |e| role_pos.set(e.value()) }
                                label { "permissions" }
                                input { placeholder: "device:read,tunnel:create", value: "{role_perms}", oninput: move |e| role_perms.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Create custom role" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Users ({snap.users.len()})" }
                div {
                    if snap.users.is_empty() {
                        div { class: "empty", "No users registered." }
                    } else {
                        table {
                            thead { tr { th { "user" } th { "role" } th { "status" } th { "last active" } th { "" } } }
                            tbody {
                                for u in &snap.users {
                                    {
                                        let selected_role = role_drafts
                                            .read()
                                            .get(&u.id)
                                            .cloned()
                                            .unwrap_or_else(|| u.role.clone());
                                        let uid_chg = u.id.clone();
                                        let uid_set = u.id.clone();
                                        let uid_del = u.id.clone();
                                        let r_save = selected_role.clone();
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        let tone = match u.status.as_str() {
                                            "active" => StatusTone::Ok,
                                            "invited" => StatusTone::Warn,
                                            _ => StatusTone::Fail,
                                        };
                                        rsx! {
                                            tr {
                                                td { b { "{u.name}" } span { class: "sub", code { "{u.email}" } } }
                                                td {
                                                    form {
                                                        class: "inline",
                                                        onsubmit: move |ev: FormEvent| {
                                                            ev.prevent_default();
                                                            let client = c1.clone();
                                                            let id = uid_set.clone();
                                                            let rl = r_save.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.set_user_role(&client, &id, rl).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        select {
                                                            value: "{selected_role}",
                                                            onchange: move |e| {
                                                                role_drafts.write().insert(uid_chg.clone(), e.value());
                                                            },
                                                            for rn in &role_names {
                                                                option { value: "{rn}", "{rn}" }
                                                            }
                                                        }
                                                        button { r#type: "submit", class: "ghost small", "Set" }
                                                    }
                                                }
                                                td { Badge { label: u.status.clone(), tone } }
                                                td { class: "mute", "{fmt_when(u.last_active_at.as_deref())}" }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Remove".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c2.clone();
                                                            let id = uid_del.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_user(&client, &id).await {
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
                h3 { "Roles & Permissions ({snap.roles.len()})" }
                div {
                    if snap.roles.is_empty() {
                        div { class: "empty", "No custom roles configured." }
                    } else {
                        table {
                            thead { tr { th { class: "num", "pos" } th { "role" } th { "permissions" } th { "" } } }
                            tbody {
                                for r in &snap.roles {
                                    {
                                        let rid = r.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { class: "num", "{r.position}" }
                                                td { b { "{r.name}" } }
                                                td {
                                                    span { class: "tag-list",
                                                        for p in &r.permissions {
                                                            Badge { label: p.clone(), tone: StatusTone::None }
                                                        }
                                                    }
                                                }
                                                td { class: "num",
                                                    if r.name != "owner" {
                                                        ConfirmButton {
                                                            label: "Delete".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let id = rid.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.delete_role(&client, &id).await {
                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            }
                                                        }
                                                    } else {
                                                        span { class: "mute", "built-in" }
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

        if cur_tab == "keys" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "key".to_owned(), size: 15 }
                        "Create API key"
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
                                    let o = if key_org().is_empty() { fb_org.clone() } else { key_org() };
                                    let req = CreateApiKeyReq {
                                        org: o,
                                        name: key_name(),
                                        scopes: split_csv(&key_scopes()),
                                        ttl_days: key_ttl().parse().unwrap_or(90),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_api_key(&client, req).await {
                                            Ok(_) => {
                                                key_name.set(String::new());
                                                on_flash.call(Flash::success("Created API key"));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{key_org}", onchange: move |e| key_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "name" }
                                input { required: true, placeholder: "ci-runner", value: "{key_name}", oninput: move |e| key_name.set(e.value()) }
                                label { "scopes" }
                                input { placeholder: "network:read,tunnel:write", value: "{key_scopes}", oninput: move |e| key_scopes.set(e.value()) }
                                label { "TTL (days)" }
                                input { r#type: "number", min: "1", max: "3650", value: "{key_ttl}", oninput: move |e| key_ttl.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Create API key" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "API Keys ({snap.api_keys.len()})" }
                div {
                    if snap.api_keys.is_empty() {
                        div { class: "empty", "No API keys created." }
                    } else {
                        table {
                            thead { tr { th { "key" } th { "scopes" } th { "expires" } th { "state" } th { "" } } }
                            tbody {
                                for k in &snap.api_keys {
                                    {
                                        let kid = k.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { b { "{k.name}" } span { class: "sub", code { "{k.prefix}…" } } }
                                                td {
                                                    span { class: "tag-list",
                                                        for sc in &k.scopes {
                                                            Badge { label: sc.clone(), tone: StatusTone::None }
                                                        }
                                                    }
                                                }
                                                td { class: "mute", "{fmt_when(k.expires_at.as_deref())}" }
                                                td { Badge { label: if k.revoked_at.is_some() { "revoked" } else { "active" }, tone: if k.revoked_at.is_some() { StatusTone::Fail } else { StatusTone::Ok } } }
                                                td { class: "num",
                                                    if k.revoked_at.is_none() {
                                                        ConfirmButton {
                                                            label: "Revoke".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let id = kid.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.revoke_api_key(&client, &id).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            }
                                                        }
                                                    } else {
                                                        span { class: "mute", "{fmt_when(k.revoked_at.as_deref())}" }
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

        if cur_tab == "tokens" {
            div { class: "toolbar",
                form {
                    class: "joined",
                    onsubmit: {
                        let c = transport.clone();
                        move |ev: FormEvent| {
                            ev.prevent_default();
                            let jti = revoke_jti().trim().to_owned();
                            if jti.is_empty() {
                                return;
                            }
                            let client = c.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.revoke_auth_token(&client, &jti).await {
                                    Ok(r) => {
                                        revoke_jti.set(String::new());
                                        on_flash.call(Flash::success(r.message));
                                    }
                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                }
                                store.set(st);
                            });
                        }
                    },
                    input {
                        placeholder: "Revoke PQ JWT by JTI tombstone…",
                        value: "{revoke_jti}",
                        oninput: move |e| revoke_jti.set(e.value()),
                    }
                    button { r#type: "submit", class: "danger small", "Revoke JTI" }
                }
            }

            section { class: "set",
                h3 { "Post-Quantum Auth Tokens ({snap.auth_tokens.len()})" }
                div {
                    if snap.auth_tokens.is_empty() {
                        div { class: "empty", "No PQ JWT auth tokens recorded." }
                    } else {
                        table {
                            thead { tr { th { "jti" } th { "name" } th { "subject" } th { "created" } th { "expires" } th { "state" } th { "" } } }
                            tbody {
                                for tok in &snap.auth_tokens {
                                    {
                                        let jti = tok.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { code { "{short_id(&tok.id, 18)}" } }
                                                td { b { if tok.name.is_empty() { "—" } else { "{tok.name}" } } }
                                                td { code { "{tok.subject}" } }
                                                td { class: "mute", "{fmt_when(Some(&tok.created_at))}" }
                                                td { class: "mute", "{fmt_when(tok.expires_at.as_deref())}" }
                                                td {
                                                    Badge {
                                                        label: if tok.revoked { "revoked" } else { "active" },
                                                        tone: if tok.revoked { StatusTone::Fail } else { StatusTone::Ok }
                                                    }
                                                }
                                                td { class: "num",
                                                    if !tok.revoked {
                                                        ConfirmButton {
                                                            label: "Revoke".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let id = jti.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.revoke_auth_token(&client, &id).await {
                                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                    store.set(st);
                                                                });
                                                            }
                                                        }
                                                    } else {
                                                        span { class: "mute", "revoked" }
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

        if cur_tab == "logs" {
            {
                let q = log_query().trim().to_ascii_lowercase();
                let filtered: Vec<_> = snap
                    .audit_logs
                    .iter()
                    .filter(|l| {
                        q.is_empty()
                            || format!("{} {} {} {} {}", l.actor, l.action, l.resource, l.detail, l.outcome)
                                .to_ascii_lowercase()
                                .contains(&q)
                    })
                    .cloned()
                    .collect();
                rsx! {
                    div { class: "toolbar",
                        div { class: "joined",
                            input {
                                placeholder: "Filter actor, action, resource…",
                                value: "{log_query}",
                                oninput: move |e| log_query.set(e.value()),
                            }
                            button { r#type: "button", class: "ghost", aria_label: "Filter",
                                Icon { name: "search".to_owned(), size: 15 }
                            }
                        }
                        form {
                            class: "inline",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_org = snap.organizations.first().map(|o| o.slug.clone());
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let o = if verify_org().is_empty() { fb_org.clone() } else { Some(verify_org()) };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.verify_audit(&client, o).await {
                                            Ok(r) => {
                                                if r.ok {
                                                    on_flash.call(Flash::success(format!(
                                                        "Audit chain verified for {} ({} events)",
                                                        r.org, r.events_verified
                                                    )));
                                                } else {
                                                    on_flash.call(Flash::error(r.message));
                                                }
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            select { value: "{verify_org}", onchange: move |e| verify_org.set(e.value()),
                                for o in &snap.organizations {
                                    option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                }
                            }
                            button { r#type: "submit", class: "ghost small", "Verify HMAC chain" }
                        }
                        a {
                            class: "btn ghost small",
                            href: "/bff/v1/warp/export/audit.ndjson",
                            download: "warp-audit.ndjson",
                            Icon { name: "download".to_owned(), size: 14 }
                            "Export NDJSON"
                        }
                    }

                    if let Some(av) = &audit_verify {
                        div { class: if av.ok { "sim-result ok" } else { "sim-result fail" },
                            style: "margin-bottom: var(--s4); margin-top: 0;",
                            Badge {
                                label: if av.ok { "HMAC VALID" } else { "HMAC BROKEN" },
                                tone: if av.ok { StatusTone::Ok } else { StatusTone::Fail }
                            }
                            span { "org {av.org} · {av.events_verified} events verified · {av.message}" }
                        }
                    }

                    section { class: "set",
                        h3 { "Audit Log Stream ({filtered.len()})" }
                        div {
                            if filtered.is_empty() {
                                div { class: "empty", "No audit events match this filter." }
                            } else {
                                table {
                                    thead {
                                        tr {
                                            th { class: "num", "seq" }
                                            th { "time" }
                                            th { "actor" }
                                            th { "action" }
                                            th { "resource" }
                                            th { "outcome" }
                                            th { "detail" }
                                            th { "" }
                                        }
                                    }
                                    tbody {
                                        for l in &filtered {
                                            {
                                                let tone = match l.outcome.as_str() {
                                                    "ok" | "allow" => StatusTone::Ok,
                                                    "denied" => StatusTone::Warn,
                                                    _ => StatusTone::Fail,
                                                };
                                                let seq = l.sequence;
                                                let is_open = expanded_audit() == Some(seq);
                                                let before_pretty = l.diff_before.as_deref().map(|raw| {
                                                    serde_json::from_str::<serde_json::Value>(raw)
                                                        .and_then(|v| serde_json::to_string_pretty(&v))
                                                        .unwrap_or_else(|_| raw.to_owned())
                                                });
                                                let after_pretty = l.diff_after.as_deref().map(|raw| {
                                                    serde_json::from_str::<serde_json::Value>(raw)
                                                        .and_then(|v| serde_json::to_string_pretty(&v))
                                                        .unwrap_or_else(|_| raw.to_owned())
                                                });
                                                let prev_hash_lbl = if l.prev_entry_hash.is_empty() {
                                                    "genesis".to_owned()
                                                } else {
                                                    short_id(&l.prev_entry_hash, 16)
                                                };
                                                let entry_hash_lbl = if l.entry_hash.is_empty() {
                                                    "—".to_owned()
                                                } else {
                                                    short_id(&l.entry_hash, 16)
                                                };
                                                rsx! {
                                                    tr {
                                                        td { class: "num", "{l.sequence}" }
                                                        td { class: "mute nowrap", "{fmt_when(Some(&l.time))}" }
                                                        td {
                                                            code { "{l.actor}" }
                                                            if let Some(ip) = &l.actor_ip {
                                                                span { class: "sub", code { "{ip}" } }
                                                            }
                                                        }
                                                        td { code { "{l.action}" } }
                                                        td { "{l.resource}" }
                                                        td { Badge { label: l.outcome.clone(), tone } }
                                                        td { class: "mute", if l.detail.is_empty() { "—" } else { "{l.detail}" } }
                                                        td { class: "num",
                                                            button {
                                                                r#type: "button",
                                                                class: "ghost small",
                                                                onclick: move |_| {
                                                                    if is_open {
                                                                        expanded_audit.set(None);
                                                                    } else {
                                                                        expanded_audit.set(Some(seq));
                                                                    }
                                                                },
                                                                if is_open { "Hide" } else { "Diff" }
                                                            }
                                                        }
                                                    }
                                                    if is_open {
                                                        tr { class: "drawer-row",
                                                            td { colspan: "8",
                                                                div { class: "inline-actions",
                                                                    if l.severity_id > 0 {
                                                                        Badge { label: format!("OCSF severity:{}", l.severity_id), tone: if l.severity_id >= 4 { StatusTone::Fail } else { StatusTone::None } }
                                                                    }
                                                                    if l.status_id > 0 {
                                                                        Badge { label: format!("status:{}", l.status_id), tone: StatusTone::None }
                                                                    }
                                                                    if let Some(ip) = &l.actor_ip {
                                                                        Badge { label: format!("ip:{ip}"), tone: StatusTone::None }
                                                                    }
                                                                    if !l.target_type.is_empty() {
                                                                        Badge { label: format!("target:{}", l.target_type), tone: StatusTone::None }
                                                                    }
                                                                }
                                                                if !l.prev_entry_hash.is_empty() || !l.entry_hash.is_empty() {
                                                                    div { class: "hash-chain",
                                                                        span { "Hash chain:" }
                                                                        code { "{prev_hash_lbl}" }
                                                                        span { "→" }
                                                                        code { "{entry_hash_lbl}" }
                                                                    }
                                                                }
                                                                if before_pretty.is_some() || after_pretty.is_some() {
                                                                    div { class: "diff-grid",
                                                                        div { class: "diff-pane",
                                                                            b { "diff_before" }
                                                                            pre { "{before_pretty.as_deref().unwrap_or(\"null\")}" }
                                                                        }
                                                                        div { class: "diff-pane",
                                                                            b { "diff_after" }
                                                                            pre { "{after_pretty.as_deref().unwrap_or(\"null\")}" }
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

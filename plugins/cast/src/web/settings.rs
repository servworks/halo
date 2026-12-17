//! Settings view: Cast health, Live Prometheus metrics, Accounts, Daemon secrets, Job secrets, and Pin claims.

use crate::protocol::{
    CreateCastTokenReq, CreateCastWebhookReq, DAEMON_SECRET_FIELDS, DaemonSecretStatus, PinClaim,
    PutSecretReq, parse_secret_refs,
};
use crate::state::{CastStore, LoadState};
use crate::web::fmt_when;
use dioxus::prelude::*;
use halo_core::format::format_count;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, PageBand, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

#[component]
fn PinClaimRow(
    mut store: Signal<CastStore>,
    pin: PinClaim,
    repo_names: Vec<String>,
    transport: BrowserTransport,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut target_repo = use_signal(|| pin.repo.clone());
    let key_tx = pin.key.clone();
    let key_del = pin.key.clone();
    let c_tx = transport.clone();
    let c_del = transport.clone();

    rsx! {
        tr {
            td { "data-label": "Pin",
                if let Some(name) = &pin.pin_name {
                    strong { "{name}" }
                    if name != &pin.key {
                        " "
                        code { class: "mute", "{pin.key}" }
                    }
                } else {
                    code { "{pin.key}" }
                }
            }
            td { "data-label": "Owner repo",
                if pin.repo.is_empty() {
                    span { class: "mute", "unclaimed" }
                } else {
                    code { "{pin.repo}" }
                }
            }
            td { "data-label": "Endpoint / cache",
                if let Some(ep) = pin.endpoint.as_ref().or(pin.cache.as_ref()) {
                    Badge { label: ep.clone(), tone: StatusTone::None }
                    " "
                }
                if let Some(sp) = &pin.store_path {
                    code { class: "mute", "{sp}" }
                } else if pin.endpoint.is_none() && pin.cache.is_none() {
                    span { class: "mute", "—" }
                }
            }
            td { "data-label": "Claimed", class: "mute", "{pin.updated_at.as_deref().map(fmt_when).unwrap_or_else(|| \"—\".to_owned())}" }
            td { "data-label": "", class: "num",
                span { class: "actions",
                    form {
                        class: "row inline",
                        onsubmit: move |e: Event<FormData>| {
                            e.prevent_default();
                            let client = c_tx.clone();
                            let key = key_tx.clone();
                            let repo = target_repo().trim().to_owned();
                            if repo.is_empty() {
                                on_flash.call(Flash::error("select or enter target repo owner/name"));
                                return;
                            }
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.transfer_pin(&client, &key, repo).await {
                                    Ok(res) => {
                                        store.write().pins=st.pins;
                                        on_flash.call(Flash::success(res.message));
                                    }
                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                }
                            });
                        },
                        if !repo_names.is_empty() {
                            select {
                                value: "{target_repo}",
                                onchange: move |e| target_repo.set(e.value()),
                                option { value: "", selected: target_repo().is_empty(), "select repo…" }
                                for r in &repo_names {
                                    option { value: "{r}", selected: target_repo() == *r, "{r}" }
                                }
                            }
                        } else {
                            input {
                                placeholder: "owner/name",
                                value: "{target_repo}",
                                oninput: move |e| target_repo.set(e.value()),
                            }
                        }
                        button { r#type: "submit", class: "ghost small", "Transfer" }
                    }
                    ConfirmButton {
                        label: "Release".to_owned(),
                        class: "danger small".to_owned(),
                        on_confirm: move |_| {
                            let client = c_del.clone();
                            let key = key_del.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.delete_pin(&client, &key).await {
                                    Ok(res) => {
                                        store.write().pins=st.pins;
                                        on_flash.call(Flash::success(res.message));
                                    }
                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                }
                            });
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn SettingsPage(
    section: String,
    on_section: EventHandler<String>,
    mut store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    #[props(default = false)] auto_open_add_secret: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut bank_token = use_signal(String::new);
    let mut pin_token = use_signal(String::new);

    let mut sec_name = use_signal(String::new);
    let mut sec_val = use_signal(String::new);
    let mut sec_refs = use_signal(|| "main, v*".to_owned());
    let mut sec_repo = use_signal(String::new);
    let mut filter_scope = use_signal(|| "global".to_owned());

    let mut tok_subject = use_signal(String::new);
    let mut tok_name = use_signal(String::new);
    let mut tok_validity = use_signal(|| "30d".to_owned());
    let mut tok_admin = use_signal(|| false);
    let mut tok_read = use_signal(|| "*".to_owned());
    let mut tok_trigger = use_signal(String::new);
    let mut created_token = use_signal(|| Option::<String>::None);

    let mut wh_url = use_signal(String::new);
    let mut wh_repo = use_signal(String::new);
    let mut wh_format = use_signal(|| "generic".to_owned());
    let mut wh_events = use_signal(|| "run.succeeded, run.failed".to_owned());
    let mut wh_secret = use_signal(String::new);

    let page = match section.as_str() {
        "jobs" | "service" | "pins" | "tokens" | "webhooks" => section.as_str(),
        _ => "overview",
    };
    let client = transport.clone();
    use_resource(use_reactive(
        (&is_admin, &page.to_owned()),
        move |(admin, part)| {
            let c = client.clone();
            let scope = filter_scope();
            async move {
                if !admin {
                    return;
                }
                let mut st = CastStore::default();
                match part.as_str() {
                    "jobs" => {
                        store.write().secrets = LoadState::Loading;
                        st.load_secrets(&c, (scope != "global").then_some(scope))
                            .await;
                        let mut current = store.write();
                        current.secrets_scope = st.secrets_scope;
                        current.secrets = st.secrets;
                    }
                    "service" => {
                        st.load_daemon_secrets(&c).await;
                        store.write().daemon_secrets = st.daemon_secrets;
                    }
                    "pins" => {
                        st.load_pins(&c).await;
                        store.write().pins = st.pins;
                    }
                    "tokens" => {
                        st.load_tokens(&c).await;
                        store.write().tokens = st.tokens;
                    }
                    "webhooks" => {
                        st.load_webhooks(&c).await;
                        store.write().webhooks = st.webhooks;
                    }
                    _ => {
                        st.load_metrics(&c).await;
                        st.load_analytics_overview(&c, Some(14)).await;
                        let mut current = store.write();
                        current.metrics = st.metrics;
                        current.analytics = st.analytics;
                    }
                }
            }
        },
    ));

    if !is_admin {
        return rsx! {
            PageBand { title: "Settings".to_owned(), icon: "settings".to_owned() }
            div { class: "card empty", "only cast admins on gate.bresilla.com may do that" }
        };
    }

    let current = store.read().clone();
    let readyz = current.overview.data().map(|ov| ov.readyz.clone());
    let health_status = readyz
        .as_ref()
        .map(|r| r.status.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("unreachable")
        .to_owned();
    let health_version = readyz
        .as_ref()
        .map(|r| r.version.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("—")
        .to_owned();
    let active = matches!(health_status.as_str(), "ok" | "active" | "ready");
    let running_tone = if active {
        StatusTone::Ok
    } else {
        StatusTone::Fail
    };

    let daemon_list: Vec<DaemonSecretStatus> =
        current.daemon_secrets.data().cloned().unwrap_or_else(|| {
            DAEMON_SECRET_FIELDS
                .iter()
                .map(|(n, l)| DaemonSecretStatus {
                    name: (*n).to_owned(),
                    label: (*l).to_owned(),
                    saved: false,
                    updated_at: None,
                })
                .collect()
        });
    let saved_count = daemon_list.iter().filter(|s| s.saved).count();
    let total_daemon = daemon_list.len();
    let daemon_tone = if saved_count == total_daemon && total_daemon > 0 {
        StatusTone::Ok
    } else {
        StatusTone::Fail
    };

    let repo_names: Vec<String> = current
        .overview
        .data()
        .map(|ov| {
            let mut names: Vec<String> = ov.repos.iter().map(|r| r.full_name.clone()).collect();
            names.sort();
            names.dedup();
            names
        })
        .unwrap_or_default();

    let c_save_daemon = transport.clone();
    let on_save_daemon = move |e: Event<FormData>| {
        e.prevent_default();
        let mut values = BTreeMap::new();
        let bt = bank_token().trim().to_owned();
        if !bt.is_empty() {
            values.insert("bank-token".to_owned(), bt);
        }
        let pt = pin_token().trim().to_owned();
        if !pt.is_empty() {
            values.insert("pin-token".to_owned(), pt);
        }
        if values.is_empty() {
            on_flash.call(Flash::info("nothing changed"));
            return;
        }
        let client = c_save_daemon.clone();
        spawn(async move {
            let mut st = store.read().clone();
            match st.save_daemon_secrets(&client, values).await {
                Ok(res) => {
                    bank_token.set(String::new());
                    pin_token.set(String::new());
                    store.write().daemon_secrets = st.daemon_secrets;
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let c_put_job_sec = transport.clone();
    let on_put_job_secret = move |e: Event<FormData>| {
        e.prevent_default();
        let client = c_put_job_sec.clone();
        let repo_opt = {
            let r = sec_repo().trim().to_owned();
            if r.is_empty() || r == "global" {
                None
            } else {
                Some(r)
            }
        };
        let refs = parse_secret_refs(&sec_refs());
        let req = PutSecretReq {
            name: sec_name().trim().to_owned(),
            value: sec_val(),
            refs,
            repo: repo_opt.clone(),
        };
        spawn(async move {
            let mut st = store.read().clone();
            match st.put_secret(&client, req).await {
                Ok(res) => {
                    sec_name.set(String::new());
                    sec_val.set(String::new());
                    filter_scope.set(repo_opt.unwrap_or_else(|| "global".to_owned()));
                    if st.secrets_scope == *filter_scope.peek()
                        || (st.secrets_scope.is_empty() && *filter_scope.peek() == "global")
                    {
                        let mut current = store.write();
                        current.secrets_scope = st.secrets_scope;
                        current.secrets = st.secrets;
                    }
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let bank_saved = daemon_list
        .iter()
        .find(|s| s.name == "bank-token")
        .is_some_and(|s| s.saved);
    let pin_saved = daemon_list
        .iter()
        .find(|s| s.name == "pin-token")
        .is_some_and(|s| s.saved);
    let c_clear_bank = transport.clone();
    let c_clear_pin = transport.clone();
    let c_refresh_metrics = transport.clone();
    let c_refresh_pins = transport.clone();
    let c_gc_dry = transport.clone();
    let c_gc_run = transport.clone();
    let c_create_tok = transport.clone();
    let c_create_wh = transport.clone();

    let metrics_opt = current.metrics.data().cloned();
    let analytics_opt = current.analytics.data().cloned();
    let pins_opt = current.pins.data().cloned();
    let tokens_opt = current.tokens.data().cloned();
    let webhooks_opt = current.webhooks.data().cloned();

    rsx! {
        PageBand {
            title: "Settings".to_owned(),
            icon: "settings".to_owned(),
            tabs: halo_plugin::kit::BandTab::sections(
                page,
                &[
                    ("overview", "Overview", "activity"),
                    ("jobs", "Job secrets", "key"),
                    ("service", "Service credentials", "shield"),
                    ("pins", "Pin claims", "pin"),
                    ("tokens", "Tokens", "key"),
                    ("webhooks", "Webhooks", "push"),
                ],
            ),
            on_tab: move |id: String| on_section.call(if id == "overview"{"settings".into()} else {format!("settings:{id}")}),
            summary: rsx! {
                Badge { label: format!("Cast {health_status}"), tone: running_tone }
                if page == "service" && current.daemon_secrets.data().is_some() && total_daemon>0 {Badge { label: format!("{saved_count} of {total_daemon} secrets saved"), tone: daemon_tone }}
            },
        }
        if page == "overview" {
            div { class: "grid",
                div { class: format!("tile {}", running_tone.css_class()),
                    h3 { StatusDot { tone: running_tone } "Cast" }
                    dl {
                        dt { "service" }
                        dd { code { "cast.service" } }
                        dt { "state" }
                        dd { Badge { label: health_status, tone: running_tone } }
                        dt { "version" }
                        dd { "{health_version}" }
                    }
                }
                div { class: "tile",
                    h3 {
                        "Live metrics"
                        button {
                            r#type: "button",
                            class: "ghost small",
                            style: "margin-left: auto;",
                            onclick: move |_| {
                                let client = c_refresh_metrics.clone();
                                spawn(async move {
                                        let mut st = store.read().clone();
                                        st.load_metrics(&client).await;
                                        store.write().metrics=st.metrics;
                                });
                            },
                            "Refresh"
                        }
                    }
                    if let Some(m) = metrics_opt {
                        if m.available {
                            dl {
                                dt { "runs total" }
                                dd {
                                    strong { "{format_count(m.runs_total)}" }
                                    if !m.runs_by_status.is_empty() {
                                        div { class: "chips", style: "margin-top: 4px;",
                                            for (st_name, cnt) in &m.runs_by_status {
                                                span { class: "chip", "{st_name}: {cnt}" }
                                            }
                                        }
                                    }
                                }
                                dt { "jobs total" }
                                dd {
                                    strong { "{format_count(m.jobs_total)}" }
                                    if !m.jobs_by_status.is_empty() {
                                        div { class: "chips", style: "margin-top: 4px;",
                                            for (st_name, cnt) in &m.jobs_by_status {
                                                span { class: "chip", "{st_name}: {cnt}" }
                                            }
                                        }
                                    }
                                }
                                dt { "publish queue" }
                                dd {
                                    Badge {
                                        label: format!("{} pending", m.publish_queue_pending),
                                        tone: if m.publish_queue_pending > 0 { StatusTone::Warn } else { StatusTone::Ok },
                                    }
                                }
                                dt { "S3 storage" }
                                dd {
                                    Badge {
                                        label: if m.s3_storage_configured { "configured" } else { "not configured" },
                                        tone: if m.s3_storage_configured { StatusTone::Ok } else { StatusTone::None },
                                    }
                                }
                            }
                        } else {
                            span { class: "mute", "Prometheus /metrics unreachable or empty." }
                        }
                    } else if let LoadState::Error(e)=&current.metrics{span{class:"fail","{e.message}"}} else {
                        span { class: "mute", "Loading server metrics…" }
                    }
                }
                div { class: "tile",
                    h3 { "Accounts" }
                    dl {
                        dt { "sign in" }
                        dd { a { href: "https://gate.bresilla.com", "gate.bresilla.com" } }
                        dt { "cast_users" }
                        dd { "may sign in" }
                        dt { "cast_admins" }
                        dd { "may run things" }
                    }
                }
                div { class: "tile",
                    h3 { "Analytics (14d) & GC" }
                    if let Some(a) = analytics_opt {
                        dl {
                            dt { "runs" }
                            dd { "{a.totals.runs} total · {a.totals.runs_succeeded} ok · {a.totals.runs_failed} failed" }
                            dt { "cache hit rate" }
                            dd { "{(a.cache_hit_rates.nix_cache_hit_rate * 100.0).round() as u64}% nix · {(a.cache_hit_rates.reuse_hit_rate * 100.0).round() as u64}% reuse" }
                            if let Some(p50) = a.duration_ms.p50_ms {
                                dt { "p50 / p95" }
                                dd { "{p50 / 1000}s / {a.duration_ms.p95_ms.unwrap_or(0) / 1000}s" }
                            }
                        }
                    } else {
                        span { class: "mute", "Loading analytics…" }
                    }
                    div { class: "foot",
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| {
                                let client = c_gc_dry.clone();
                                spawn(async move {
                                    match CastStore::default().run_gc(&client, true).await {
                                        Ok(r) => on_flash.call(Flash::info(format!(
                                            "GC dry run: {} runs, {} logs, {} dirs, {} artifacts",
                                            r.runs, r.logs, r.directories, r.artifacts
                                        ))),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            },
                            "GC dry-run"
                        }
                        ConfirmButton {
                            label: "Run GC".to_owned(),
                            class: "danger small".to_owned(),
                            on_confirm: move |_| {
                                let client = c_gc_run.clone();
                                spawn(async move {
                                    match CastStore::default().run_gc(&client, false).await {
                                        Ok(r) => on_flash.call(Flash::success(format!(
                                            "GC reclaimed {} runs, {} logs, {} dirs, {} artifacts",
                                            r.runs, r.logs, r.directories, r.artifacts
                                        ))),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        }
                    }
                }
            }
        } else if page == "service" {
            if let LoadState::Error(e)=&current.daemon_secrets{div{class:"card fail","{e.message}"}} else if current.daemon_secrets.data().is_none(){div{class:"card mute","Loading credential status…"}} else {
                section { class: "set",
                    h3 { StatusDot { tone: daemon_tone } "Service credentials" }
                    div {
                        p { class: "mute",
                            "Stored encrypted in Cast via HTTP API; an empty field keeps what is saved, and nothing saved is shown again."
                        }
                        form { class: "fields secrets", onsubmit: on_save_daemon,
                            label { r#for: "secret-bank-token",
                                "bank token that may push to every cache "
                                if bank_saved {
                                    Badge { label: "saved", tone: StatusTone::Ok }
                                } else {
                                    Badge { label: "missing", tone: StatusTone::Fail }
                                }
                            }
                            div { class: "row",
                                input {
                                    id: "secret-bank-token",
                                    r#type: "password",
                                    autocomplete: "off",
                                    style: "flex: 1;",
                                    placeholder: if bank_saved { "saved; type to replace" } else { "not set" },
                                    value: "{bank_token}",
                                    oninput: move |e| bank_token.set(e.value()),
                                }
                                if bank_saved {
                                    ConfirmButton {
                                        label: "Clear".to_owned(),
                                        class: "danger small".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c_clear_bank.clone();
                                            spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_daemon_secret(&client, "bank-token").await {
                                                        Ok(res) => {
                                                            store.write().daemon_secrets=st.daemon_secrets;
                                                            on_flash.call(Flash::success(res.message));
                                                        }
                                                        Err(err) => on_flash.call(Flash::error(err.message)),
                                                    }
                                            });
                                        }
                                    }
                                }
                            }
                            label { r#for: "secret-pin-token",
                                "pin token of bank.bresilla.com "
                                if pin_saved {
                                    Badge { label: "saved", tone: StatusTone::Ok }
                                } else {
                                    Badge { label: "missing", tone: StatusTone::Fail }
                                }
                            }
                            div { class: "row",
                                input {
                                    id: "secret-pin-token",
                                    r#type: "password",
                                    autocomplete: "off",
                                    style: "flex: 1;",
                                    placeholder: if pin_saved { "saved; type to replace" } else { "not set" },
                                    value: "{pin_token}",
                                    oninput: move |e| pin_token.set(e.value()),
                                }
                                if pin_saved {
                                    ConfirmButton {
                                        label: "Clear".to_owned(),
                                        class: "danger small".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c_clear_pin.clone();
                                            spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_daemon_secret(&client, "pin-token").await {
                                                        Ok(res) => {
                                                            store.write().daemon_secrets=st.daemon_secrets;
                                                            on_flash.call(Flash::success(res.message));
                                                        }
                                                        Err(err) => on_flash.call(Flash::error(err.message)),
                                                    }
                                            });
                                        }
                                    }
                                }
                            }
                            span {}
                            button { r#type: "submit", "Save credentials" }
                        }
                        details { class: "reveal ghost",
                            summary {
                                Icon { name: "key".to_owned(), size: 15 }
                                "Where the tokens come from"
                            }
                            div { class: "panel",
                                table { class: "record-table",
                                    thead { tr { th { "token" } th { "where to get it" } } }
                                    tbody {
                                        tr {
                                            td { "data-label": "Token", "bank token" }
                                            td { "data-label": "Where to get it",
                                                span { class: "mute",
                                                    "bank.bresilla.com → Settings → auth tokens, all caches: name "
                                                    code { "ci" }
                                                    ", pull and push"
                                                }
                                            }
                                        }
                                        tr {
                                            td { "data-label": "Token", "pin token" }
                                            td { "data-label": "Where to get it",
                                                span { class: "mute", "bank.bresilla.com → Settings → pin token" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if page == "jobs" {
            section { class: "set",
                h3 {
                    "Job secrets"
                    if let Some(secs) = current.secrets.data() {
                        span { class: "note", "{secs.len()} stored ({filter_scope})" }
                    }
                }
                div {
                    div { class: "tb",
                        label { class: "mute", "scope" }
                        select {
                            value: "{filter_scope}",
                            onchange: move |e| {
                                let val = e.value();
                                filter_scope.set(val.clone());
                                sec_repo.set(if val=="global"{String::new()} else {val});
                            },
                            option { value: "global", selected: filter_scope() == "global", "global" }
                            for r in &repo_names {
                                option { value: "{r}", selected: filter_scope() == *r, "{r}" }
                            }
                        }
                    }
                    details { class: "reveal", open: auto_open_add_secret,
                        summary {
                            Icon { name: "plus".to_owned(), size: 15 }
                            "Add job secret"
                        }
                        div { class: "panel",
                            form { class: "fields", onsubmit: on_put_job_secret,
                                label { "name" }
                                input {
                                    required: true,
                                    placeholder: "SIGNING_KEY (uppercase A-Z, 0-9, _)",
                                    value: "{sec_name}",
                                    oninput: move |e| sec_name.set(e.value()),
                                }
                                label { "scope" }
                                select {
                                    value: "{sec_repo}",
                                    onchange: move |e| sec_repo.set(e.value()),
                                    option { value: "", selected: sec_repo().is_empty(), "global" }
                                    for r in &repo_names {
                                        option { value: "{r}", selected: sec_repo() == *r, "{r}" }
                                    }
                                }
                                label { "allowed refs" }
                                input {
                                    required: true,
                                    placeholder: "main, v* (or * for all refs)",
                                    value: "{sec_refs}",
                                    oninput: move |e| sec_refs.set(e.value()),
                                }
                                label { "value" }
                                input {
                                    required: true,
                                    r#type: "password",
                                    value: "{sec_val}",
                                    oninput: move |e| sec_val.set(e.value()),
                                }
                                span {}
                                button { r#type: "submit", "Save secret" }
                            }
                        }
                    }
                    if let Some(secs) = current.secrets.data() {
                        if secs.is_empty() {
                            div { class: "empty", "No job secrets stored for this scope." }
                        } else {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "name" }
                                        th { "scope" }
                                        th { "refs" }
                                        th { "created" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for s in secs {
                                        {
                                            let sname = s.name.clone();
                                            let sscope = s.scope.clone();
                                            let c = transport.clone();
                                            let created_disp = s
                                                .created_at
                                                .as_deref()
                                                .or(s.updated_at.as_deref())
                                                .map(fmt_when)
                                                .unwrap_or_else(|| "—".to_owned());
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Name", code { "{s.name}" } }
                                                    td { "data-label": "Scope", "{s.scope}" }
                                                    td { "data-label": "Refs",
                                                        if s.refs.is_empty() {
                                                            span { class: "mute", "—" }
                                                        } else {
                                                            div { class: "chips",
                                                                for r in &s.refs {
                                                                    span { class: "chip", "{r}" }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    td { "data-label": "Created", class: "mute", "{created_disp}" }
                                                    td { "data-label": "", class: "num",
                                                        ConfirmButton {
                                                            label: "Delete".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c.clone();
                                                                let name = sname.clone();
                                                                let repo = if sscope.is_empty() || sscope == "global" {
                                                                    None
                                                                } else {
                                                                    Some(sscope.clone())
                                                                };
                                                                spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.delete_secret(&client, &name, repo).await {
                                                                            Ok(res) => {
                                                                                if st.secrets_scope==*filter_scope.peek() || (st.secrets_scope.is_empty() && *filter_scope.peek()=="global"){
                                                                                    let mut current=store.write();
                                                                                    current.secrets_scope=st.secrets_scope;
                                                                                    current.secrets=st.secrets;
                                                                                }
                                                                                on_flash.call(Flash::success(res.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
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
                    } else if let LoadState::Error(e)=&current.secrets{div{class:"fail","{e.message}"}} else {div{class:"mute","Loading job secrets…"}}
                }
            }
        } else if page == "tokens" {
            section { class: "set",
                h3 {
                    "API Tokens"
                    if let Some(ref list) = tokens_opt {
                        span { class: "note", "{list.len()} issued" }
                    }
                }
                div {
                    if let Some(raw_tok) = created_token() {
                        div { class: "flash ok",
                            span { "Copy your new token now (shown once): " }
                            code { "{raw_tok}" }
                            " "
                            CopyButton { text: raw_tok, title: "Copy token".to_owned() }
                        }
                    }
                    details { class: "reveal",
                        summary {
                            Icon { name: "plus".to_owned(), size: 15 }
                            "Issue token"
                        }
                        div { class: "panel",
                            form {
                                class: "fields",
                                onsubmit: move |e: Event<FormData>| {
                                    e.prevent_default();
                                    let client = c_create_tok.clone();
                                    let split_csv = |s: &str| -> Vec<String> {
                                        s.split(',')
                                            .map(str::trim)
                                            .filter(|x| !x.is_empty())
                                            .map(str::to_owned)
                                            .collect()
                                    };
                                    let req = CreateCastTokenReq {
                                        subject: tok_subject().trim().to_owned(),
                                        name: {
                                            let n = tok_name().trim().to_owned();
                                            (!n.is_empty()).then_some(n)
                                        },
                                        validity: {
                                            let v = tok_validity().trim().to_owned();
                                            (!v.is_empty()).then_some(v)
                                        },
                                        admin: tok_admin(),
                                        read: split_csv(&tok_read()),
                                        trigger: split_csv(&tok_trigger()),
                                        ..Default::default()
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_token(&client, req).await {
                                            Ok(res) => {
                                                created_token.set(Some(res.token));
                                                tok_subject.set(String::new());
                                                tok_name.set(String::new());
                                                store.write().tokens = st.tokens;
                                                on_flash.call(Flash::success("token created"));
                                            }
                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                        }
                                    });
                                },
                                label { "subject" }
                                input { required: true, placeholder: "ci-bot", value: "{tok_subject}", oninput: move |e| tok_subject.set(e.value()) }
                                label { "name" }
                                input { placeholder: "optional label", value: "{tok_name}", oninput: move |e| tok_name.set(e.value()) }
                                label { "validity" }
                                input { placeholder: "30d", value: "{tok_validity}", oninput: move |e| tok_validity.set(e.value()) }
                                label { "read scopes" }
                                input { placeholder: "* or owner/repo", value: "{tok_read}", oninput: move |e| tok_read.set(e.value()) }
                                label { "trigger scopes" }
                                input { placeholder: "owner/repo", value: "{tok_trigger}", oninput: move |e| tok_trigger.set(e.value()) }
                                label { "admin" }
                                label { class: "check",
                                    input { r#type: "checkbox", checked: tok_admin(), onchange: move |e| tok_admin.set(e.checked()) }
                                    " full admin token"
                                }
                                span {}
                                button { r#type: "submit", "Issue token" }
                            }
                        }
                    }
                    if let Some(list) = tokens_opt {
                        if list.is_empty() {
                            div { class: "empty", "No API tokens issued." }
                        } else {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "name / jti" }
                                        th { "subject" }
                                        th { "status" }
                                        th { "expires" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for t in list {
                                        {
                                            let jti_rev = t.jti.clone();
                                            let c_rev = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { "data-label": "Token",
                                                        if !t.name.is_empty() { strong { "{t.name}" } " " }
                                                        code { class: "mute", "{t.jti.chars().take(12).collect::<String>()}" }
                                                    }
                                                    td { "data-label": "Subject", "{t.subject}" }
                                                    td { "data-label": "Status",
                                                        Badge {
                                                            label: if t.revoked { "revoked" } else { "active" },
                                                            tone: if t.revoked { StatusTone::Fail } else { StatusTone::Ok },
                                                        }
                                                    }
                                                    td { "data-label": "Expires", class: "mute",
                                                        "{t.expires_at.as_deref().map(fmt_when).unwrap_or_else(|| \"—\".to_owned())}"
                                                    }
                                                    td { "data-label": "", class: "num",
                                                        if !t.revoked {
                                                            ConfirmButton {
                                                                label: "Revoke".to_owned(),
                                                                class: "danger small".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c_rev.clone();
                                                                    let jti = jti_rev.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.revoke_token(&client, &jti).await {
                                                                            Ok(res) => {
                                                                                store.write().tokens = st.tokens;
                                                                                on_flash.call(Flash::success(res.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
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
                    } else if let LoadState::Error(e) = &current.tokens {
                        div { class: "fail", "{e.message}" }
                    } else {
                        div { class: "empty", "Loading tokens…" }
                    }
                }
            }
        } else if page == "webhooks" {
            section { class: "set",
                h3 {
                    "Outbound webhooks"
                    if let Some(ref list) = webhooks_opt {
                        span { class: "note", "{list.len()} configured" }
                    }
                }
                div {
                    details { class: "reveal",
                        summary {
                            Icon { name: "plus".to_owned(), size: 15 }
                            "Add webhook"
                        }
                        div { class: "panel",
                            form {
                                class: "fields",
                                onsubmit: move |e: Event<FormData>| {
                                    e.prevent_default();
                                    let client = c_create_wh.clone();
                                    let events: Vec<String> = wh_events()
                                        .split(',')
                                        .map(str::trim)
                                        .filter(|x| !x.is_empty())
                                        .map(str::to_owned)
                                        .collect();
                                    let req = CreateCastWebhookReq {
                                        repo: {
                                            let r = wh_repo().trim().to_owned();
                                            (!r.is_empty()).then_some(r)
                                        },
                                        url: wh_url().trim().to_owned(),
                                        format: wh_format(),
                                        events,
                                        secret: {
                                            let s = wh_secret().trim().to_owned();
                                            (!s.is_empty()).then_some(s)
                                        },
                                        enabled: true,
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_webhook(&client, req).await {
                                            Ok(_) => {
                                                wh_url.set(String::new());
                                                wh_secret.set(String::new());
                                                store.write().webhooks = st.webhooks;
                                                on_flash.call(Flash::success("webhook added"));
                                            }
                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                        }
                                    });
                                },
                                label { "target URL" }
                                input { required: true, placeholder: "https://hooks.example/cast", value: "{wh_url}", oninput: move |e| wh_url.set(e.value()) }
                                label { "repo (optional)" }
                                select {
                                    value: "{wh_repo}",
                                    onchange: move |e| wh_repo.set(e.value()),
                                    option { value: "", selected: wh_repo().is_empty(), "all repositories" }
                                    for r in &repo_names {
                                        option { value: "{r}", selected: wh_repo() == *r, "{r}" }
                                    }
                                }
                                label { "format" }
                                select {
                                    value: "{wh_format}",
                                    onchange: move |e| wh_format.set(e.value()),
                                    option { value: "generic", "generic" }
                                    option { value: "slack", "slack" }
                                    option { value: "discord", "discord" }
                                    option { value: "ntfy", "ntfy" }
                                }
                                label { "events" }
                                input { placeholder: "run.succeeded, run.failed", value: "{wh_events}", oninput: move |e| wh_events.set(e.value()) }
                                label { "HMAC secret" }
                                input { r#type: "password", placeholder: "optional signing secret", value: "{wh_secret}", oninput: move |e| wh_secret.set(e.value()) }
                                span {}
                                button { r#type: "submit", "Add webhook" }
                            }
                        }
                    }
                    if let Some(list) = webhooks_opt {
                        if list.is_empty() {
                            div { class: "empty", "No outbound webhooks configured." }
                        } else {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "URL" }
                                        th { "scope" }
                                        th { "format" }
                                        th { "events" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for w in list {
                                        {
                                            let wid_test = w.id.clone();
                                            let wid_del = w.id.clone();
                                            let c_test = transport.clone();
                                            let c_del = transport.clone();
                                            rsx! {
                                                tr {
                                                    td { "data-label": "URL", code { "{w.url}" } }
                                                    td { "data-label": "Scope", "{w.repo.as_deref().unwrap_or(\"global\")}" }
                                                    td { "data-label": "Format", Badge { label: w.format.clone(), tone: StatusTone::None } }
                                                    td { "data-label": "Events", span { class: "mute", "{w.events.join(\", \")}" } }
                                                    td { "data-label": "", class: "num",
                                                        span { class: "actions",
                                                            button {
                                                                r#type: "button",
                                                                class: "ghost small",
                                                                onclick: move |_| {
                                                                    let client = c_test.clone();
                                                                    let id = wid_test.clone();
                                                                    spawn(async move {
                                                                        match CastStore::default().test_webhook(&client, &id).await {
                                                                            Ok(d) => {
                                                                                if d.succeeded {
                                                                                    on_flash.call(Flash::success(format!("test delivered (HTTP {})", d.status_code.unwrap_or(200))));
                                                                                } else {
                                                                                    on_flash.call(Flash::error(d.error.unwrap_or_else(|| "test delivery failed".to_owned())));
                                                                                }
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                    });
                                                                },
                                                                "Test"
                                                            }
                                                            ConfirmButton {
                                                                label: "Delete".to_owned(),
                                                                class: "danger small".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c_del.clone();
                                                                    let id = wid_del.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.delete_webhook(&client, &id).await {
                                                                            Ok(res) => {
                                                                                store.write().webhooks = st.webhooks;
                                                                                on_flash.call(Flash::success(res.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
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
                    } else if let LoadState::Error(e) = &current.webhooks {
                        div { class: "fail", "{e.message}" }
                    } else {
                        div { class: "empty", "Loading webhooks…" }
                    }
                }
            }
        } else {
            section { class: "set",
                h3 {
                    "Pin claims"
                    if let Some(ref list) = pins_opt {
                        span { class: "note", "{list.len()} claimed" }
                    }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| {
                            let client = c_refresh_pins.clone();
                            spawn(async move {
                                    let mut st = store.read().clone();
                                    st.load_pins(&client).await;
                                    store.write().pins=st.pins;
                            });
                        },
                        "Refresh"
                    }
                }
                div {
                    if let Some(list) = pins_opt {
                        if list.is_empty() {
                            div { class: "empty", "No cast-claimed pins." }
                        } else {
                            table { class: "record-table",
                                thead {
                                    tr {
                                        th { "pin" }
                                        th { "owner repo" }
                                        th { "endpoint / cache" }
                                        th { "claimed" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for pin in list {
                                        PinClaimRow {
                                            key: "{pin.key}",
                                            store,
                                            pin,
                                            repo_names: repo_names.clone(),
                                            transport: transport.clone(),
                                            on_flash,
                                        }
                                    }
                                }
                            }
                        }
                    } else if let LoadState::Error(e)=&current.pins{div{class:"fail","{e.message}"}} else {
                        div { class: "empty", "Loading pin claims…" }
                    }
                }
            }
        }
    }
}

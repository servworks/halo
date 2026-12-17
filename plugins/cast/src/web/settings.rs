//! Settings view: Cast health, Live Prometheus metrics, Accounts, Daemon secrets, Job secrets, and Pin claims.

use crate::protocol::{
    DAEMON_SECRET_FIELDS, DaemonSecretStatus, PinClaim, PutSecretReq, parse_secret_refs,
};
use crate::state::{CastStore, LoadState};
use crate::web::fmt_when;
use dioxus::prelude::*;
use halo_core::format::format_count;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, StatusDot},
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
            td { "data-label": "Pin key", code { "{pin.key}" } }
            td { "data-label": "Owner repo",
                if pin.repo.is_empty() {
                    span { class: "mute", "unclaimed" }
                } else {
                    code { "{pin.repo}" }
                }
            }
            td { "data-label": "Store path",
                if let Some(cache) = &pin.cache {
                    Badge { label: cache.clone(), tone: StatusTone::None }
                    " "
                }
                if let Some(sp) = &pin.store_path {
                    code { class: "mute", "{sp}" }
                } else if pin.cache.is_none() {
                    span { class: "mute", "—" }
                }
            }
            td { "data-label": "Updated", class: "mute", "{pin.updated_at.as_deref().map(fmt_when).unwrap_or_else(|| \"—\".to_owned())}" }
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

    let page = match section.as_str() {
        "jobs" | "service" | "pins" => section.as_str(),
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
                    _ => {
                        st.load_metrics(&c).await;
                        store.write().metrics = st.metrics;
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

    let metrics_opt = current.metrics.data().cloned();
    let pins_opt = current.pins.data().cloned();

    rsx! {
        PageBand {
            title: "Settings".to_owned(),
            icon: "settings".to_owned(),
            tabs: halo_plugin::kit::BandTab::sections(page,&[("overview","Overview","activity"),("jobs","Job secrets","key"),("service","Service credentials","shield"),("pins","Pin claims","pin")]),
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
            }
        } else if page == "service" {
            if let LoadState::Error(e)=&current.daemon_secrets{div{class:"card fail","{e.message}"}} else if current.daemon_secrets.data().is_none(){div{class:"card mute","Loading credential status…"}} else {
                section { class: "set",
                    h3 { StatusDot { tone: daemon_tone } "Service credentials" }
                    div {
                        p { class: "mute",
                            "Saving restarts Cast with them; an empty field keeps what is saved, and nothing saved is shown again."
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
                            button { r#type: "submit", "Save and restart Cast" }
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
                                        th { "pin key" }
                                        th { "owner repo" }
                                        th { "cache / store path" }
                                        th { "updated" }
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

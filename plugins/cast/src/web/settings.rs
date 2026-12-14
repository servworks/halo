//! Settings view: Cast health, Accounts info, Daemon secrets (bank-token/pin-token), and Job secrets.

use crate::protocol::{DAEMON_SECRET_FIELDS, DaemonSecretStatus, PutSecretReq};
use crate::state::CastStore;
use crate::web::fmt_when;
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

#[component]
pub fn SettingsPage(
    mut store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut bank_token = use_signal(String::new);
    let mut pin_token = use_signal(String::new);

    let mut sec_name = use_signal(String::new);
    let mut sec_val = use_signal(String::new);
    let mut sec_repo = use_signal(String::new);
    let mut filter_scope = use_signal(|| "global".to_owned());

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
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let c_scope = transport.clone();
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
        let req = PutSecretReq {
            name: sec_name().trim().to_owned(),
            value: sec_val(),
            repo: repo_opt.clone(),
        };
        spawn(async move {
            let mut st = store.read().clone();
            match st.put_secret(&client, req).await {
                Ok(res) => {
                    sec_name.set(String::new());
                    sec_val.set(String::new());
                    filter_scope.set(repo_opt.unwrap_or_else(|| "global".to_owned()));
                    store.set(st);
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

    rsx! {
        PageBand {
            title: "Settings".to_owned(),
            icon: "settings".to_owned(),
            summary: rsx! {
                Badge { label: format!("Cast {health_status}"), tone: running_tone }
                Badge { label: format!("{saved_count} of {total_daemon} secrets saved"), tone: daemon_tone }
            },
        }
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
        section { class: "set",
            h3 { StatusDot { tone: daemon_tone } "Secrets" }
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
                                                store.set(st);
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
                                                store.set(st);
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
                        table {
                            thead { tr { th { "token" } th { "where to get it" } } }
                            tbody {
                                tr {
                                    td { "bank token" }
                                    td {
                                        span { class: "mute",
                                            "bank.bresilla.com → Settings → auth tokens, all caches: name "
                                            code { "ci" }
                                            ", pull and push"
                                        }
                                    }
                                }
                                tr {
                                    td { "pin token" }
                                    td {
                                        span { class: "mute", "bank.bresilla.com → Settings → pin token" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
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
                            let repo_arg = if val == "global" { None } else { Some(val) };
                            let client = c_scope.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                st.load_secrets(&client, repo_arg).await;
                                store.set(st);
                            });
                        },
                        option { value: "global", selected: filter_scope() == "global", "global" }
                        for r in &repo_names {
                            option { value: "{r}", selected: filter_scope() == *r, "{r}" }
                        }
                    }
                }
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add job secret"
                    }
                    div { class: "panel",
                        form { class: "fields", onsubmit: on_put_job_secret,
                            label { "name" }
                            input {
                                required: true,
                                placeholder: "SIGNING_KEY",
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
                        table {
                            thead {
                                tr {
                                    th { "name" }
                                    th { "scope" }
                                    th { "updated" }
                                    th { class: "num", "" }
                                }
                            }
                            tbody {
                                for s in secs {
                                    {
                                        let sname = s.name.clone();
                                        let sscope = s.scope.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { code { "{s.name}" } }
                                                td { "{s.scope}" }
                                                td { class: "mute", "{s.updated_at.as_deref().map(fmt_when).unwrap_or_else(|| \"—\".to_owned())}" }
                                                td { class: "num",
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
                                                                        store.set(st);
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
            }
        }
    }
}

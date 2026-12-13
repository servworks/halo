//! Dioxus web plugin and views for the `info` (hive, nest & dump status) app.

use crate::protocol::{DumpAction, DumpChangeRequest, ViewLayout};
use crate::state::{InfoStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_relative_time};
use halo_plugin::{
    kit::{Badge, ConfirmButton, StatGrid, StatusDot, UsageBar},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};

pub struct InfoWebPlugin;

impl HaloWebPlugin for InfoWebPlugin {
    fn id(&self) -> &'static str {
        "info"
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
            InfoView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_flash,
            }
        }
    }
}

#[component]
pub fn InfoView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(InfoStore::new);
    let mut loaded = use_signal(|| false);
    let mut new_name = use_signal(String::new);
    let mut new_kind = use_signal(|| "btrbk".to_owned());
    let mut new_host = use_signal(String::new);
    let mut new_user = use_signal(|| "dump".to_owned());
    let mut new_repo = use_signal(String::new);
    let mut new_keep = use_signal(|| "14d 8w 12m".to_owned());

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let client = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&client).await;
                store.set(st);
            });
            let poll_client = t_init.clone();
            spawn(async move {
                loop {
                    gloo_timers::future::TimeoutFuture::new(30_000).await;
                    let mut st = store.read().clone();
                    st.refresh(&poll_client).await;
                    store.set(st);
                }
            });
        }
    });

    let current = store.read().clone();
    let t_refresh = transport.clone();
    let layout_label = match current.layout {
        ViewLayout::Machine => "by machine",
        ViewLayout::Function => "by function",
    };

    rsx! {
        div { class: "pagehead",
            div {
                h1 { "info" }
                div { class: "summary", "Hive, nest & backup dump targets · auto-refresh 30s" }
            }
            div { class: "row",
                button {
                    class: "ghost small",
                    onclick: move |_| store.write().toggle_layout(),
                    "Layout: {layout_label}"
                }
                button {
                    class: "ghost small",
                    onclick: move |_| {
                        let c = t_refresh.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            st.refresh(&c).await;
                            store.set(st);
                        });
                    },
                    "Refresh"
                }
            }
        }

        match &current.snapshot {
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card", "Loading status snapshot..." } },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(snap) => {
                let problems = current.filtered_problems();
                let fail_count = snap.problems.iter().filter(|p| p.state == StatusTone::Fail).count();
                let warn_count = snap.problems.iter().filter(|p| p.state == StatusTone::Warn).count();
                let hive = snap.hosts.get("hive").and_then(|h| h.as_ref());
                let nest = snap.hosts.get("nest").and_then(|h| h.as_ref());

                rsx! {
                    StatGrid {
                        items: vec![
                            ("Failures".into(), fail_count.to_string()),
                            ("Warnings".into(), warn_count.to_string()),
                            ("Containers".into(), hive.map(|h| h.containers.len()).unwrap_or(0).to_string()),
                            ("Dump targets".into(), snap.targets.len().to_string()),
                        ]
                    }

                    if active_tab == "overview" {
                        section { class: "set",
                            h3 {
                                span { "Active Problems ({problems.len()})" }
                                div { class: "row",
                                    button {
                                        class: "ghost small",
                                        onclick: move |_| store.write().problem_host_filter = None,
                                        "All"
                                    }
                                    button {
                                        class: "ghost small",
                                        onclick: move |_| store.write().problem_host_filter = Some("hive".to_owned()),
                                        "hive"
                                    }
                                    button {
                                        class: "ghost small",
                                        onclick: move |_| store.write().problem_host_filter = Some("nest".to_owned()),
                                        "nest"
                                    }
                                    button {
                                        class: "ghost small",
                                        onclick: move |_| store.write().problem_host_filter = Some("dump".to_owned()),
                                        "dump"
                                    }
                                }
                            }
                            div { class: "body",
                                if problems.is_empty() {
                                    div { class: "empty", "All systems healthy." }
                                } else {
                                    for p in problems {
                                        div { class: "row", style: "padding: 4px 0;",
                                            StatusDot { tone: p.state }
                                            Badge { label: p.host.clone(), tone: p.state }
                                            span { "{p.text}" }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "hive" || active_tab == "overview" {
                        if let Some(h) = hive {
                            section { class: "set",
                                h3 { "Hive Containers & Certs ({format_relative_time(h.at, snap.now)})" }
                                div { class: "body scroll",
                                    table {
                                        thead { tr { th { "Container" } th { "Active" } th { "Sub" } } }
                                        tbody {
                                            for c in &h.containers {
                                                {
                                                    let tone = if c.active.as_deref() == Some("active") { StatusTone::Ok } else { StatusTone::Fail };
                                                    rsx! {
                                                        tr {
                                                            td { "{c.unit.as_deref().unwrap_or(\"-\")}" }
                                                            td { Badge { label: c.active.clone().unwrap_or_default(), tone } }
                                                            td { class: "mute", "{c.sub.as_deref().unwrap_or(\"-\")}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if !h.certs.is_empty() {
                                        h2 { "Sites & TLS Certificates" }
                                        table {
                                            thead { tr { th { "Site" } th { "HTTP" } th { "Expires" } } }
                                            tbody {
                                                for cert in &h.certs {
                                                    tr {
                                                        td { "{cert.name}" }
                                                        td { "{cert.code.map(|c| c.to_string()).unwrap_or_else(|| \"-\".into())}" }
                                                        td { "{format_relative_time(cert.until, snap.now)}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "nest" || active_tab == "overview" {
                        if let Some(n) = nest {
                            section { class: "set",
                                h3 { "Nest Disks & Storage ({format_relative_time(n.at, snap.now)})" }
                                div { class: "body scroll",
                                    table {
                                        thead { tr { th { "Mount" } th { "Usage" } th { "Used / Size" } } }
                                        tbody {
                                            for d in &n.disks {
                                                {
                                                    let ratio = if d.size > 0 { d.used as f64 / d.size as f64 } else { 0.0 };
                                                    rsx! {
                                                        tr {
                                                            td { code { "{d.target}" } }
                                                            td { UsageBar { ratio } }
                                                            td { class: "num", "{format_bytes(d.used)} / {format_bytes(d.size)}" }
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

                    if active_tab == "dump" {
                        section { class: "set",
                            h3 { "Add Dump Target" }
                            div { class: "body",
                                div { class: "fields",
                                    label { "Name" }
                                    input { placeholder: "offsite-1", value: "{new_name}", oninput: move |e| new_name.set(e.value()) }
                                    label { "Kind" }
                                    select { value: "{new_kind}", onchange: move |e| new_kind.set(e.value()),
                                        option { value: "btrbk", "btrbk" }
                                        option { value: "restic", "restic" }
                                    }
                                    if new_kind() == "btrbk" {
                                        label { "Host" }
                                        input { placeholder: "pc2.warp", value: "{new_host}", oninput: move |e| new_host.set(e.value()) }
                                        label { "User" }
                                        input { value: "{new_user}", oninput: move |e| new_user.set(e.value()) }
                                    } else {
                                        label { "Repository" }
                                        input { placeholder: "s3:https://silo.bresilla.com/backups", value: "{new_repo}", oninput: move |e| new_repo.set(e.value()) }
                                    }
                                    label { "Keep" }
                                    input { value: "{new_keep}", oninput: move |e| new_keep.set(e.value()) }
                                }
                                div { class: "tb", style: "margin-top: 10px;",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let req = DumpChangeRequest {
                                                        name: new_name(),
                                                        kind: Some(new_kind()),
                                                        host: Some(new_host()),
                                                        user: Some(new_user()),
                                                        repository: Some(new_repo()),
                                                        keep: Some(new_keep()),
                                                        ..Default::default()
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.submit_dump(&client, DumpAction::Add, req).await {
                                                            Ok(res) => {
                                                                new_name.set(String::new());
                                                                on_flash.call(Flash::success(res.message));
                                                            }
                                                            Err(err) => on_flash.call(Flash::error(err.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Add target"
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        section { class: "set",
                            h3 { "Configured Dump Targets" }
                            div { class: "body scroll",
                                if snap.targets.is_empty() {
                                    div { class: "empty", "No dump targets configured." }
                                } else {
                                    table {
                                        thead { tr { th { "Target" } th { "Kind" } th { "Destination" } th { "State" } th { "" } } }
                                        tbody {
                                            for (name, target) in &snap.targets {
                                                {
                                                    let tname = name.clone();
                                                    let is_removed = target.state.as_deref() == Some("removed");
                                                    let dest = target.host.as_deref().or(target.repository.as_deref()).unwrap_or("-");
                                                    let c = transport.clone();
                                                    rsx! {
                                                        tr {
                                                            td { b { "{name}" } }
                                                            td { "{target.kind}" }
                                                            td { code { "{dest}" } }
                                                            td { Badge { label: target.state.clone().unwrap_or_else(|| "active".into()), tone: if is_removed { StatusTone::Warn } else { StatusTone::Ok } } }
                                                            td { class: "num",
                                                                ConfirmButton {
                                                                    label: if is_removed { "Forget".to_owned() } else { "Remove".to_owned() },
                                                                    on_confirm: move |_| {
                                                                        let client = c.clone();
                                                                        let act = if is_removed { DumpAction::Forget } else { DumpAction::Remove };
                                                                        let req = DumpChangeRequest { name: tname.clone(), ..Default::default() };
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.submit_dump(&client, act, req).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(err) => on_flash.call(Flash::error(err.message)),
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
            }
        }
    }
}

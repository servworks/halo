//! Dioxus web plugin and views for the `info` (hive, nest & dump status) app.

use crate::protocol::{DumpAction, DumpChangeRequest, HostReport, ViewLayout};
use crate::state::{InfoStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_duration, format_relative_time};
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, StatusDot, UsageBar},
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

fn host_tone(problems: &[crate::protocol::StatusProblem], host: &str) -> StatusTone {
    let mut worst = StatusTone::Ok;
    for p in problems {
        if p.host == host {
            match p.state {
                StatusTone::Fail => return StatusTone::Fail,
                StatusTone::Warn => worst = StatusTone::Warn,
                _ => {}
            }
        }
    }
    worst
}

fn render_machine_tile(
    host: &str,
    data: Option<&HostReport>,
    now: i64,
    tone: StatusTone,
) -> Element {
    let Some(h) = data else {
        return rsx! {
            div { class: "tile",
                h3 { StatusDot { tone: StatusTone::Fail } "{host}" }
                dl { dt { "report" } dd { "none" } }
            }
        };
    };
    let v = h.vitals.as_ref();
    let mem = v.and_then(|x| x.mem.as_ref());
    let mem_total = mem.and_then(|m| m.total).unwrap_or(0);
    let mem_avail = mem.and_then(|m| m.available).unwrap_or(0);
    let mem_used = mem_total.saturating_sub(mem_avail);
    let mem_ratio = if mem_total > 0 {
        mem_used as f64 / mem_total as f64
    } else {
        0.0
    };
    let load_str = v
        .map(|x| {
            let nums: Vec<String> = x.load.iter().map(|n| format!("{n:.2}")).collect();
            let base = nums.join(" · ");
            match x.cpus {
                Some(c) if !base.is_empty() => format!("{base} on {c} CPUs"),
                _ if !base.is_empty() => base,
                _ => "—".to_owned(),
            }
        })
        .unwrap_or_else(|| "—".to_owned());
    let uptime_str = v
        .and_then(|x| x.uptime)
        .map(format_duration)
        .unwrap_or_else(|| "—".to_owned());
    let temp_str = v
        .and_then(|x| x.temp)
        .map(|t| format!("{t:.0} °C"))
        .unwrap_or_else(|| "—".to_owned());
    let kernel_str = v
        .and_then(|x| x.kernel.clone())
        .unwrap_or_else(|| "—".to_owned());

    rsx! {
        div { class: "tile",
            h3 { StatusDot { tone } "{host}" }
            dl {
                dt { "report" } dd { "{format_relative_time(h.at, now)}" }
                dt { "up" } dd { "{uptime_str}" }
                dt { "load" } dd { "{load_str}" }
                dt { "memory" }
                dd {
                    if mem_total > 0 {
                        UsageBar { ratio: mem_ratio }
                        " "
                        span { class: "mute", "{format_bytes(mem_used)} of {format_bytes(mem_total)}" }
                    } else {
                        "—"
                    }
                }
                dt { "CPU" } dd { "{temp_str}" }
                dt { "failed units" } dd { "{h.failed.len()}" }
                dt { "kernel" } dd { "{kernel_str}" }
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
    let (band_title, band_icon) = match active_tab.as_str() {
        "hive" => ("Hive", "server"),
        "nest" => ("Nest", "drive"),
        "dump" => ("Backups & Dump", "history"),
        _ => ("Overview", "overview"),
    };
    let is_machine = current.layout == ViewLayout::Machine;

    rsx! {
        PageBand {
            title: band_title.to_owned(),
            icon: band_icon.to_owned(),
            summary: Some(rsx! {
                div { class: "seg",
                    button {
                        r#type: "button",
                        class: if is_machine { "on" } else { "" },
                        onclick: move |_| store.write().layout = ViewLayout::Machine,
                        "by machine"
                    }
                    button {
                        r#type: "button",
                        class: if !is_machine { "on" } else { "" },
                        onclick: move |_| store.write().layout = ViewLayout::Function,
                        "by function"
                    }
                }
            }),
        }

        match &current.snapshot {
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty", "Loading status snapshot…" } },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(snap) => {
                let problems = current.filtered_problems();
                let overall_tone = if snap.problems.iter().any(|p| p.state == StatusTone::Fail) {
                    StatusTone::Fail
                } else if snap.problems.iter().any(|p| p.state == StatusTone::Warn) {
                    StatusTone::Warn
                } else {
                    StatusTone::Ok
                };
                let hive = snap.hosts.get("hive").and_then(|h| h.as_ref());
                let nest = snap.hosts.get("nest").and_then(|h| h.as_ref());

                let hive_containers_up = hive
                    .map(|h| h.containers.iter().filter(|c| c.active.as_deref() == Some("active")).count())
                    .unwrap_or(0);
                let hive_containers_total = hive.map(|h| h.containers.len()).unwrap_or(0);
                let hive_sites_ok = hive
                    .map(|h| h.certs.iter().filter(|c| c.code.is_some_and(|code| (200..500).contains(&code))).count())
                    .unwrap_or(0);
                let hive_sites_total = hive.map(|h| h.certs.len()).unwrap_or(0);
                let cache_stored: u64 = hive
                    .and_then(|h| h.cache_stats.as_ref())
                    .map(|cs| cs.chunks.iter().filter(|c| c.state == "V").filter_map(|c| c.size).sum())
                    .unwrap_or(0);
                let hive_nix_size = hive.and_then(|h| h.nix_store.as_ref()).and_then(|n| n.size);
                let nest_nix_size = nest.and_then(|n| n.nix_store.as_ref()).and_then(|n| n.size);

                rsx! {
                    if active_tab == "overview" {
                        div { class: "grid",
                            {render_machine_tile("hive", hive, snap.now, host_tone(&snap.problems, "hive"))}
                            div { class: "tile",
                                h3 { "hive at a glance" }
                                dl {
                                    dt { "containers" } dd { "{hive_containers_up} of {hive_containers_total} running" }
                                    dt { "sites" } dd { "{hive_sites_ok} of {hive_sites_total} answering" }
                                    dt { "cache" } dd { "{format_bytes(cache_stored)}" }
                                    dt { "Nix store" } dd { "{hive_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                }
                            }
                            {render_machine_tile("nest", nest, snap.now, host_tone(&snap.problems, "nest"))}
                            div { class: "tile",
                                h3 { "nest at a glance" }
                                dl {
                                    dt { "disks" } dd { "{nest.map(|n| n.disks.len()).unwrap_or(0)} mounted" }
                                    dt { "dump targets" } dd { "{snap.targets.len()} configured" }
                                    dt { "Nix store" } dd { "{nest_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                }
                            }
                        }

                        section { class: "set",
                            h3 {
                                StatusDot { tone: overall_tone }
                                "Problems"
                            }
                            div {
                                if problems.is_empty() {
                                    div { class: "empty mute", "nothing failed and nothing to look at" }
                                } else {
                                    ul { class: "problems",
                                        for p in problems {
                                            li {
                                                StatusDot { tone: p.state }
                                                span { "{p.text}" }
                                                Badge { label: p.host.clone(), tone: p.state }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if active_tab == "hive" {
                        div { class: "grid",
                            {render_machine_tile("hive", hive, snap.now, host_tone(&snap.problems, "hive"))}
                            div { class: "tile",
                                h3 { "hive at a glance" }
                                dl {
                                    dt { "containers" } dd { "{hive_containers_up} of {hive_containers_total} running" }
                                    dt { "sites" } dd { "{hive_sites_ok} of {hive_sites_total} answering" }
                                    dt { "cache" } dd { "{format_bytes(cache_stored)}" }
                                    dt { "Nix store" } dd { "{hive_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                }
                            }
                        }
                        if let Some(h) = hive {
                            section { class: "set",
                                h3 { "Containers on hive" }
                                div {
                                    table {
                                        thead { tr { th { "container" } th { "state" } th { "sub" } } }
                                        tbody {
                                            for c in &h.containers {
                                                {
                                                    let unit = c.unit.as_deref().unwrap_or("-");
                                                    let name = unit.trim_start_matches("container@").trim_end_matches(".service");
                                                    let tone = if c.active.as_deref() == Some("active") { StatusTone::Ok } else { StatusTone::Fail };
                                                    rsx! {
                                                        tr {
                                                            td { StatusDot { tone } "{name}" }
                                                            td { Badge { label: c.active.clone().unwrap_or_default(), tone } }
                                                            td { class: "mute", "{c.sub.as_deref().unwrap_or(\"—\")}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !h.certs.is_empty() {
                                section { class: "set",
                                    h3 { "Sites & TLS certificates" }
                                    div {
                                        table {
                                            thead { tr { th { "site" } th { "HTTP" } th { "expires" } } }
                                            tbody {
                                                for cert in &h.certs {
                                                    {
                                                        let ok = cert.code.is_some_and(|c| (200..500).contains(&c));
                                                        let tone = if ok { StatusTone::Ok } else { StatusTone::Fail };
                                                        rsx! {
                                                            tr {
                                                                td { StatusDot { tone } "{cert.name}" }
                                                                td { Badge { label: cert.code.map(|c| c.to_string()).unwrap_or_else(|| "—".into()), tone } }
                                                                td { class: "mute", "{format_relative_time(cert.until, snap.now)}" }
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

                    if active_tab == "nest" {
                        div { class: "grid",
                            {render_machine_tile("nest", nest, snap.now, host_tone(&snap.problems, "nest"))}
                            div { class: "tile",
                                h3 { "nest at a glance" }
                                dl {
                                    dt { "disks" } dd { "{nest.map(|n| n.disks.len()).unwrap_or(0)} mounted" }
                                    dt { "dump targets" } dd { "{snap.targets.len()} configured" }
                                    dt { "Nix store" } dd { "{nest_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                }
                            }
                        }
                        if let Some(n) = nest {
                            section { class: "set",
                                h3 { "Disks on nest" }
                                div {
                                    table {
                                        thead { tr { th { "mount" } th { "usage" } th { class: "num", "used / size" } } }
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
                        details { class: "reveal",
                            summary {
                                Icon { name: "plus".to_owned(), size: 16 }
                                "Add dump target"
                            }
                            div { class: "panel",
                                div { class: "fields",
                                    label { "name" }
                                    input { placeholder: "offsite-1", value: "{new_name}", oninput: move |e| new_name.set(e.value()) }
                                    label { "kind" }
                                    select { value: "{new_kind}", onchange: move |e| new_kind.set(e.value()),
                                        option { value: "btrbk", "btrbk" }
                                        option { value: "restic", "restic" }
                                    }
                                    if new_kind() == "btrbk" {
                                        label { "host" }
                                        input { placeholder: "pc2.warp", value: "{new_host}", oninput: move |e| new_host.set(e.value()) }
                                        label { "user" }
                                        input { value: "{new_user}", oninput: move |e| new_user.set(e.value()) }
                                    } else {
                                        label { "repository" }
                                        input { placeholder: "s3:https://silo.bresilla.com/backups", value: "{new_repo}", oninput: move |e| new_repo.set(e.value()) }
                                    }
                                    label { "keep" }
                                    input { value: "{new_keep}", oninput: move |e| new_keep.set(e.value()) }
                                    span {}
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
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
                            h3 { "Configured dump targets" }
                            div {
                                if snap.targets.is_empty() {
                                    div { class: "empty mute", "No dump targets configured." }
                                } else {
                                    table {
                                        thead { tr { th { "target" } th { "kind" } th { "destination" } th { "state" } th { "" } } }
                                        tbody {
                                            for (name, target) in &snap.targets {
                                                {
                                                    let tname = name.clone();
                                                    let is_removed = target.state.as_deref() == Some("removed");
                                                    let dest = target.host.as_deref().or(target.repository.as_deref()).unwrap_or("—");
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

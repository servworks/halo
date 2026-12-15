//! Cluster status page with 4 sub-tabs: Overview (including live Prometheus metrics), Servers, Storage, and Health & Ops.

use crate::state::{ClusterTab, LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::{bar_state, format_bytes, format_count};
use halo_plugin::{
    kit::{Badge, BandTab, Icon, PageBand, SkeletonTiles, StatusDot, UsageBar},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn ClusterView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut refreshing = use_signal(|| false);
    let current = store.read().clone();
    let tab = current.cluster_tab;

    let (summary_el, servers_cnt, disks_cnt, storage_label) = match current.cluster.data() {
        Some(info) => {
            let health_tone = if info.servers_offline > 0 || info.drives_offline > 0 {
                StatusTone::Fail
            } else {
                StatusTone::Ok
            };
            let status = info.status.clone();
            let version = info.version.clone();
            let buckets = info.buckets;
            let objects = info.objects;
            let latency = info.latency_ms;
            let lbl = if info.mode.eq_ignore_ascii_case("fs") {
                "Storage"
            } else {
                "Disks & Pools"
            };
            let el = rsx! {
                Badge { label: status, tone: health_tone }
                if let Some(v) = version.filter(|s| !s.is_empty()) {
                    Badge { label: v, tone: StatusTone::None }
                }
                Badge { label: format!("{buckets} buckets · {} objects", format_count(objects)), tone: StatusTone::None }
                if let Some(ms) = latency {
                    Badge { label: format!("{ms:.1} ms"), tone: StatusTone::Ok }
                }
            };
            (
                Some(el),
                Some(info.servers.len().to_string()),
                Some(info.disks.len().to_string()),
                lbl,
            )
        }
        None => (None, None, None, "Storage"),
    };

    let tabs = vec![
        BandTab {
            id: "overview".to_owned(),
            label: "Overview".to_owned(),
            icon: "overview".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: tab == ClusterTab::Overview,
        },
        BandTab {
            id: "servers".to_owned(),
            label: "Servers".to_owned(),
            icon: "server".to_owned(),
            count: servers_cnt,
            tone: StatusTone::None,
            active: tab == ClusterTab::Servers,
        },
        BandTab {
            id: "disks".to_owned(),
            label: storage_label.to_owned(),
            icon: "disk".to_owned(),
            count: disks_cnt,
            tone: StatusTone::None,
            active: tab == ClusterTab::Disks,
        },
        BandTab {
            id: "ops".to_owned(),
            label: "Health & Ops".to_owned(),
            icon: "settings".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: tab == ClusterTab::Ops,
        },
    ];

    rsx! {
        PageBand {
            title: "Cluster".to_owned(),
            icon: "server".to_owned(),
            summary: summary_el,
            tabs,
            on_tab: Some(EventHandler::new(move |id: String| {
                let next = match id.as_str() {
                    "servers" => ClusterTab::Servers,
                    "disks" => ClusterTab::Disks,
                    "ops" => ClusterTab::Ops,
                    _ => ClusterTab::Overview,
                };
                store.write().cluster_tab = next;
            })),
        }

        match &current.cluster {
            LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
            LoadState::Idle | LoadState::Loading => rsx! { SkeletonTiles { count: 4 } },
            LoadState::Ready(info) => {
                let is_fs_mode = info.mode.eq_ignore_ascii_case("fs");
                let share = if info.total_bytes > 0 {
                    info.used_bytes as f64 / info.total_bytes as f64
                } else {
                    0.0
                };
                let (_, usage_tone) = bar_state(share);
                let health_tone = if info.servers_offline > 0 || info.drives_offline > 0 {
                    StatusTone::Fail
                } else {
                    StatusTone::Ok
                };
                let drives_tone = if info.drives_offline > 0 {
                    StatusTone::Fail
                } else {
                    StatusTone::Ok
                };

                match tab {
                    ClusterTab::Servers => rsx! {
                        section { class: "set",
                            h3 { "Servers" }
                            div {
                                if info.servers.is_empty() {
                                    div { class: "empty", "No server nodes reported." }
                                } else {
                                    table { class: "record-table",
                                        thead { tr { th { "endpoint" } th { "state" } th { "version" } th { "uptime" } th { "drives" } } }
                                        tbody {
                                            for s in &info.servers {
                                                {
                                                    let tone = if s.state == "online" { StatusTone::Ok } else { StatusTone::Fail };
                                                    rsx! {
                                                        tr {
                                                            td { "data-label": "Endpoint", StatusDot { tone } code { "{s.endpoint}" } }
                                                            td { "data-label": "State", Badge { label: s.state.clone(), tone } }
                                                            td { "data-label": "Version", "{s.version}" }
                                                            td { "data-label": "Uptime", "{s.uptime}" }
                                                            td { "data-label": "Drives", "{s.drives_online} online / {s.drives_offline} offline" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },
                    ClusterTab::Disks => rsx! {
                        if is_fs_mode {
                            section { class: "set",
                                h3 { "Filesystem Storage (fs mode)" }
                                div {
                                    p { class: "mute", style: "margin-top: 0;",
                                        "This silo instance runs in single-node filesystem gateway mode; erasure coding pools apply only to distributed deployments."
                                    }
                                    dl { class: "kv",
                                        dt { "Storage mode" } dd { Badge { label: "fs".to_owned(), tone: StatusTone::Ok } }
                                        dt { "Buckets" } dd { "{info.buckets}" }
                                        dt { "Total objects" } dd { "{format_count(info.objects)}" }
                                        dt { "Used bytes" } dd { "{format_bytes(info.used_bytes)}" }
                                        if info.total_bytes > 0 {
                                            dt { "Capacity" } dd { UsageBar { ratio: share } }
                                        }
                                    }
                                }
                            }
                        } else if !info.pools.is_empty() {
                            section { class: "set",
                                h3 { "Storage Pools" }
                                div {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "pool" }
                                                th { "volume" }
                                                th { "status" }
                                                th { "rebalance / decomm" }
                                                th { "used / total" }
                                                th { "usage" }
                                            }
                                        }
                                        tbody {
                                            for p in &info.pools {
                                                {
                                                    let p_ratio = if p.total_bytes > 0 { p.used_bytes as f64 / p.total_bytes as f64 } else { 0.0 };
                                                    let p_tone = if p.status == "active" && p.availability == "online" { StatusTone::Ok } else { StatusTone::Warn };
                                                    rsx! {
                                                        tr {
                                                            td { "data-label": "Pool", "#{p.id}" }
                                                            td { "data-label": "Volume", code { "{p.cmdline}" } }
                                                            td { "data-label": "Status", Badge { label: format!("{} · {}", p.status, p.availability), tone: p_tone } }
                                                            td { "data-label": "Rebalance / decommission", "{p.rebalance_status} / {p.decommission_status}" }
                                                            td { "data-label": "Used / total", "{format_bytes(p.used_bytes)} / {format_bytes(p.total_bytes)}" }
                                                            td { "data-label": "Usage", UsageBar { ratio: p_ratio } }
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
                            h3 { if is_fs_mode { "Storage Root" } else { "Drives" } }
                            div {
                                if info.disks.is_empty() {
                                    div { class: "empty", "No storage volumes reported." }
                                } else {
                                    table { class: "record-table",
                                        thead { tr { th { "path" } th { "server" } th { "state" } th { "used" } th { "usage" } } }
                                        tbody {
                                            for d in &info.disks {
                                                {
                                                    let d_ratio = if d.total_bytes > 0 { d.used_bytes as f64 / d.total_bytes as f64 } else { 0.0 };
                                                    let d_tone = if d.state == "ok" { StatusTone::Ok } else { StatusTone::Fail };
                                                    let state_label = if d.healing { "healing".to_owned() } else { d.state.clone() };
                                                    rsx! {
                                                        tr {
                                                            td { "data-label": "Path", StatusDot { tone: d_tone } code { "{d.path}" } }
                                                            td { "data-label": "Server", code { "{d.endpoint}" } }
                                                            td { "data-label": "State", Badge { label: state_label, tone: d_tone } }
                                                            td { "data-label": "Used",
                                                                if d.total_bytes > 0 {
                                                                    "{format_bytes(d.used_bytes)} / {format_bytes(d.total_bytes)}"
                                                                } else {
                                                                    "{format_bytes(d.used_bytes)}"
                                                                }
                                                            }
                                                            td { "data-label": "Usage",
                                                                if d.total_bytes > 0 {
                                                                    UsageBar { ratio: d_ratio }
                                                                } else {
                                                                    span { class: "mute", "fs root" }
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
                    },
                    ClusterTab::Ops => {
                        let c_ref = transport.clone();
                        rsx! {
                            div { class: "tb",
                                div { class: "spacer" }
                                button {
                                    r#type: "button",
                                    class: "ghost",
                                    disabled: refreshing(),
                                    onclick: move |_| {
                                        refreshing.set(true);
                                        let client = c_ref.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            st.load_cluster(&client).await;
                                            let ok = st.cluster.is_ready();
                                            store.set(st);
                                            refreshing.set(false);
                                            if ok {
                                                on_flash.call(Flash::success("Cluster health refreshed"));
                                            } else {
                                                on_flash.call(Flash::error("Failed to refresh cluster health"));
                                            }
                                        });
                                    },
                                    Icon { name: "refresh".to_owned(), size: 15 }
                                    if refreshing() { "Refreshing…" } else { "Refresh health" }
                                }
                            }

                            if let Some(m) = &info.metrics {
                                section { class: "set",
                                    h3 { "Prometheus Counters (/metrics)" }
                                    div {
                                        dl { class: "kv",
                                            dt { "silo_s3_requests_total" }
                                            dd { code { "{format_count(m.s3_requests_total)}" } }
                                            dt { "silo_s3_authz_denied_total" }
                                            dd {
                                                Badge {
                                                    label: format_count(m.s3_authz_denied_total),
                                                    tone: if m.s3_authz_denied_total > 0 { StatusTone::Warn } else { StatusTone::Ok },
                                                }
                                            }
                                            dt { "silo_tokens_issued_total" }
                                            dd { code { "{format_count(m.tokens_issued_total)}" } }
                                        }
                                    }
                                }
                            }

                            section { class: "set",
                                h3 { "Identity Providers" }
                                div {
                                    if info.idp_providers.is_empty() {
                                        div { class: "empty", "UI authentication handled via OIDC → gate.bresilla.com" }
                                    } else {
                                        table { class: "record-table",
                                            thead { tr { th { "provider" } th { "type" } th { "status" } th { "endpoint" } } }
                                            tbody {
                                                for p in &info.idp_providers {
                                                    {
                                                        let ep = if p.endpoint.is_empty() { "—" } else { p.endpoint.as_str() };
                                                        rsx! {
                                                            tr {
                                                                td { "data-label": "Provider", code { "{p.name}" } }
                                                                td { "data-label": "Type", "{p.r#type}" }
                                                                td { "data-label": "Status",
                                                                    Badge {
                                                                        label: if p.enabled { "enabled" } else { "disabled" },
                                                                        tone: if p.enabled { StatusTone::Ok } else { StatusTone::None }
                                                                    }
                                                                }
                                                                td { "data-label": "Endpoint", code { "{ep}" } }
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
                                h3 { "Deployment Info" }
                                div {
                                    dl { class: "kv",
                                        dt { "Deployment ID" }
                                        dd { code { "{info.deployment_id.as_deref().unwrap_or(\"—\")}" } }
                                        dt { "Region" }
                                        dd { code { "{info.region.as_deref().unwrap_or(\"us-east-1\")}" } }
                                        dt { "Storage engine" }
                                        dd { code { "{info.version.as_deref().unwrap_or(\"—\")}" } }
                                        dt { "Storage mode" }
                                        dd { code { "{info.mode}" } }
                                    }
                                }
                            }
                        }
                    },
                    ClusterTab::Overview => rsx! {
                        div { class: "grid",
                            div { class: "tile",
                                h3 {
                                    StatusDot { tone: health_tone }
                                    "Service"
                                }
                                dl {
                                    dt { "online" } dd { "{info.servers_online}" }
                                    dt { "offline" } dd { "{info.servers_offline}" }
                                    dt { "mode" } dd { Badge { label: info.mode.clone(), tone: StatusTone::None } }
                                }
                            }
                            div { class: "tile",
                                h3 {
                                    StatusDot { tone: usage_tone }
                                    "Capacity"
                                }
                                dl {
                                    dt { "used" } dd { "{format_bytes(info.used_bytes)}" }
                                    dt { "buckets" } dd { "{info.buckets}" }
                                    dt { "objects" } dd { "{format_count(info.objects)}" }
                                    if info.total_bytes > 0 {
                                        dt { "usage" } dd { UsageBar { ratio: share } }
                                    }
                                }
                            }
                            if let Some(m) = &info.metrics {
                                div { class: "tile",
                                    h3 {
                                        StatusDot { tone: StatusTone::Ok }
                                        "S3 Requests"
                                    }
                                    dl {
                                        dt { "total" } dd { strong { "{format_count(m.s3_requests_total)}" } }
                                        dt { "metric" } dd { code { "silo_s3_requests_total" } }
                                    }
                                }
                                div { class: "tile",
                                    h3 {
                                        StatusDot { tone: if m.s3_authz_denied_total > 0 { StatusTone::Warn } else { StatusTone::Ok } }
                                        "Authz Denials"
                                    }
                                    dl {
                                        dt { "denied" } dd { strong { "{format_count(m.s3_authz_denied_total)}" } }
                                        dt { "metric" } dd { code { "silo_s3_authz_denied_total" } }
                                    }
                                }
                                div { class: "tile",
                                    h3 {
                                        StatusDot { tone: StatusTone::Ok }
                                        "Tokens Issued"
                                    }
                                    dl {
                                        dt { "issued" } dd { strong { "{format_count(m.tokens_issued_total)}" } }
                                        dt { "metric" } dd { code { "silo_tokens_issued_total" } }
                                    }
                                }
                            } else {
                                div { class: "tile",
                                    h3 {
                                        StatusDot { tone: drives_tone }
                                        "Storage"
                                    }
                                    dl {
                                        dt { "online" } dd { "{info.drives_online}" }
                                        dt { "offline" } dd { "{info.drives_offline}" }
                                        dt { "mode" } dd { "{info.mode}" }
                                    }
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

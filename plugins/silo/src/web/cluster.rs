//! Cluster status page with 4 sub-tabs: Overview, Servers, Disks & Pools, and Health & Ops.

use crate::state::{ClusterTab, LoadState, SiloStore};
use dioxus::prelude::*;
use halo_core::format::{bar_state, format_bytes};
use halo_plugin::{
    kit::{Badge, BandTab, Icon, PageBand, StatusDot, UsageBar},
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

    let (summary_el, servers_cnt, disks_cnt) = match current.cluster.data() {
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
            let el = rsx! {
                Badge { label: status, tone: health_tone }
                if let Some(v) = version.filter(|s| !s.is_empty()) {
                    Badge { label: v, tone: StatusTone::None }
                }
                Badge { label: format!("{buckets} buckets · {objects} objects"), tone: StatusTone::None }
                if let Some(ms) = latency {
                    Badge { label: format!("{ms:.1} ms"), tone: StatusTone::Ok }
                }
            };
            (
                Some(el),
                Some(info.servers.len().to_string()),
                Some(info.disks.len().to_string()),
            )
        }
        None => (None, None, None),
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
            label: "Disks & Pools".to_owned(),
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
            LoadState::Idle | LoadState::Loading => rsx! { div { class: "card empty mute", "Loading cluster status…" } },
            LoadState::Ready(info) => {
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
                                    table {
                                        thead { tr { th { "endpoint" } th { "state" } th { "version" } th { "uptime" } th { "drives" } } }
                                        tbody {
                                            for s in &info.servers {
                                                {
                                                    let tone = if s.state == "online" { StatusTone::Ok } else { StatusTone::Fail };
                                                    rsx! {
                                                        tr {
                                                            td { StatusDot { tone } code { "{s.endpoint}" } }
                                                            td { Badge { label: s.state.clone(), tone } }
                                                            td { "{s.version}" }
                                                            td { "{s.uptime}" }
                                                            td { "{s.drives_online} online / {s.drives_offline} offline" }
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
                        if !info.pools.is_empty() {
                            section { class: "set",
                                h3 { "Storage Pools" }
                                div {
                                    table {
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
                                                            td { "#{p.id}" }
                                                            td { code { "{p.cmdline}" } }
                                                            td { Badge { label: format!("{} · {}", p.status, p.availability), tone: p_tone } }
                                                            td { "{p.rebalance_status} / {p.decommission_status}" }
                                                            td { "{format_bytes(p.used_bytes)} / {format_bytes(p.total_bytes)}" }
                                                            td { UsageBar { ratio: p_ratio } }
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
                            h3 { "Drives" }
                            div {
                                if info.disks.is_empty() {
                                    div { class: "empty", "No drives reported." }
                                } else {
                                    table {
                                        thead { tr { th { "path" } th { "server" } th { "state" } th { "used / total" } th { "usage" } } }
                                        tbody {
                                            for d in &info.disks {
                                                {
                                                    let d_ratio = if d.total_bytes > 0 { d.used_bytes as f64 / d.total_bytes as f64 } else { 0.0 };
                                                    let d_tone = if d.state == "ok" { StatusTone::Ok } else { StatusTone::Fail };
                                                    let state_label = if d.healing { "healing".to_owned() } else { d.state.clone() };
                                                    rsx! {
                                                        tr {
                                                            td { StatusDot { tone: d_tone } code { "{d.path}" } }
                                                            td { code { "{d.endpoint}" } }
                                                            td { Badge { label: state_label, tone: d_tone } }
                                                            td { "{format_bytes(d.used_bytes)} / {format_bytes(d.total_bytes)}" }
                                                            td { UsageBar { ratio: d_ratio } }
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

                            section { class: "set",
                                h3 { "Scanner" }
                                div {
                                    if let Some(sc) = &info.scanner {
                                        dl { class: "kv",
                                            dt { "Health" }
                                            dd { Badge { label: sc.health.clone(), tone: if sc.health == "healthy" { StatusTone::Ok } else { StatusTone::Warn } } }
                                            dt { "Freshness" }
                                            dd { Badge { label: sc.freshness.clone(), tone: if sc.freshness == "fresh" { StatusTone::Ok } else { StatusTone::Warn } } }
                                            dt { "Current cycle" }
                                            dd { "{sc.current_cycle}" }
                                            dt { "Active / queued scans" }
                                            dd { "{sc.active_scans} active · {sc.queued_scans} queued" }
                                        }
                                    } else {
                                        div { class: "empty", "scanner status unavailable" }
                                    }
                                }
                            }

                            section { class: "set",
                                h3 { "Identity Providers" }
                                div {
                                    if info.idp_providers.is_empty() {
                                        div { class: "empty", "UI authentication handled via OIDC → gate.bresilla.com" }
                                    } else {
                                        table {
                                            thead { tr { th { "provider" } th { "type" } th { "status" } th { "endpoint" } } }
                                            tbody {
                                                for p in &info.idp_providers {
                                                    {
                                                        let ep = if p.endpoint.is_empty() { "—" } else { p.endpoint.as_str() };
                                                        rsx! {
                                                            tr {
                                                                td { code { "{p.name}" } }
                                                                td { "{p.r#type}" }
                                                                td {
                                                                    Badge {
                                                                        label: if p.enabled { "enabled" } else { "disabled" },
                                                                        tone: if p.enabled { StatusTone::Ok } else { StatusTone::None }
                                                                    }
                                                                }
                                                                td { code { "{ep}" } }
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
                                    "Servers"
                                }
                                dl {
                                    dt { "online" } dd { "{info.servers_online}" }
                                    dt { "offline" } dd { "{info.servers_offline}" }
                                    dt { "mode" } dd { "{info.mode}" }
                                }
                            }
                            div { class: "tile",
                                h3 {
                                    StatusDot { tone: drives_tone }
                                    "Drives"
                                }
                                dl {
                                    dt { "online" } dd { "{info.drives_online}" }
                                    dt { "offline" } dd { "{info.drives_offline}" }
                                    dt { "pools" } dd { "{info.pools.len().max(1)}" }
                                }
                            }
                            div { class: "tile",
                                h3 {
                                    StatusDot { tone: usage_tone }
                                    "Capacity"
                                }
                                dl {
                                    dt { "used" } dd { "{format_bytes(info.used_bytes)}" }
                                    dt { "total" } dd { "{format_bytes(info.total_bytes)}" }
                                    dt { "usage" } dd { UsageBar { ratio: share } }
                                }
                            }
                            if let Some(sc) = &info.scanner {
                                {
                                    let sc_tone = if sc.health == "healthy" { StatusTone::Ok } else { StatusTone::Warn };
                                    rsx! {
                                        a {
                                            class: "tile",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                store.write().cluster_tab = ClusterTab::Ops;
                                            },
                                            h3 {
                                                StatusDot { tone: sc_tone }
                                                "Scanner"
                                            }
                                            dl {
                                                dt { "health" } dd { Badge { label: sc.health.clone(), tone: sc_tone } }
                                                dt { "freshness" } dd { "{sc.freshness}" }
                                                dt { "cycle" } dd { "{sc.current_cycle}" }
                                            }
                                        }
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

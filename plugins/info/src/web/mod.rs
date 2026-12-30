//! Dioxus web plugin and views for the `info` (hive, nest & dump status) app.

mod dump;
mod helpers;
mod hive;
mod overview;
mod storage;

use crate::protocol::{
    StatusSnapshot, TimeWindow, ViewLayout, build_diagnostics_markdown, is_pki_ca_entry,
};
use crate::state::{InfoStore, LoadState};
use dioxus::prelude::*;
use dump::DumpView;
use halo_core::{
    PaletteItem, PaletteKind,
    format::{format_bytes, format_relative_time},
};
use halo_plugin::{
    kit::{
        Badge, BandTab, Icon, LiveStatusPill, PageBand, ShortcutHint, SkeletonRows, SkeletonTiles,
        copy_with_feedback, set_palette_items, set_plugin_shortcuts,
    },
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone};
use helpers::{host_tone, topic_tone};
use hive::{CacheView, ContainersView, SitesView, TimersView};
use overview::{
    ProblemsSection, render_failed_and_storage_units, render_machine_detail_view,
    render_machine_tile,
};
use storage::{BackupsView, DisksView, NixView, SharesView};

const POLL_INTERVAL_SECS: u32 = 30;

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
        let is_admin = host.session.as_ref().is_some_and(|s| s.is_admin);
        rsx! {
            InfoView {
                transport: host.transport,
                active_tab: host.active_tab,
                nav_seq: host.nav_seq,
                is_admin,
                on_flash,
            }
        }
    }
}

fn parse_route_tab(raw: &str) -> (&str, Option<&str>) {
    if let Some((sec, rest)) = raw.split_once(':') {
        (sec, Some(rest))
    } else {
        (raw, None)
    }
}

fn push_dynamic_palette(snap: &StatusSnapshot) {
    let mut items = Vec::new();
    if let Some(Some(hive)) = snap.hosts.get("hive") {
        for c in &hive.containers {
            let unit = c.unit.as_deref().unwrap_or("");
            let name = unit
                .trim_start_matches("container@")
                .trim_end_matches(".service");
            if !name.is_empty() {
                items.push(PaletteItem {
                    id: format!("info:ctr:{name}"),
                    label: name.to_owned(),
                    description: format!(
                        "Container on hive ({})",
                        c.sub.as_deref().unwrap_or("unknown")
                    ),
                    icon: "box".to_owned(),
                    kind: PaletteKind::Entity,
                    target: "tab:hive:containers".to_owned(),
                    is_current: false,
                });
            }
        }
        for cert in &hive.certs {
            if !is_pki_ca_entry(cert) {
                items.push(PaletteItem {
                    id: format!("info:site:{}", cert.name),
                    label: cert.name.clone(),
                    description: "Site & TLS certificate".to_owned(),
                    icon: "globe".to_owned(),
                    kind: PaletteKind::Entity,
                    target: "tab:hive:sites".to_owned(),
                    is_current: false,
                });
            }
        }
    }
    if let Some(Some(nest_sizes)) = snap.sizes.get("nest")
        && let Some(du) = &nest_sizes.shares_du
    {
        for sh in &du.live {
            items.push(PaletteItem {
                id: format!("info:share:{}", sh.share),
                label: sh.share.clone(),
                description: format!(
                    "Share on nest ({})",
                    sh.total.map(format_bytes).unwrap_or_else(|| "—".into())
                ),
                icon: "folder".to_owned(),
                kind: PaletteKind::Entity,
                target: "tab:nest:shares".to_owned(),
                is_current: false,
            });
        }
    }
    for (name, target) in &snap.targets {
        items.push(PaletteItem {
            id: format!("info:dump:{name}"),
            label: name.clone(),
            description: format!("Dump target ({})", target.kind),
            icon: if target.kind == "restic" {
                "database".to_owned()
            } else {
                "drive".to_owned()
            },
            kind: PaletteKind::Entity,
            target: format!("tab:dump:target:{name}"),
            is_current: false,
        });
    }
    set_palette_items(items);
}

#[component]
pub fn InfoView(
    transport: BrowserTransport,
    active_tab: String,
    nav_seq: u64,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(InfoStore::new);
    let mut loaded = use_signal(|| false);
    let mut subtab = use_signal(|| "overview".to_owned());
    let mut last_route = use_signal(String::new);
    let mut last_nav_seq = use_signal(|| nav_seq);
    let mut window = use_signal(|| TimeWindow::Days30);
    let mut paused = use_signal(|| false);
    let mut countdown = use_signal(|| POLL_INTERVAL_SECS);
    let mut refreshing = use_signal(|| false);
    let mut refresh_tick = use_signal(|| 0u64);

    let (section_key, deep_subtab) = parse_route_tab(&active_tab);
    let section = section_key.to_owned();

    if last_route() != active_tab || last_nav_seq() != nav_seq {
        last_route.set(active_tab.clone());
        last_nav_seq.set(nav_seq);
        if let Some(sub) = deep_subtab {
            subtab.set(sub.to_owned());
        } else {
            subtab.set("overview".to_owned());
        }
    }

    let trigger_refresh = {
        let client = transport.clone();
        move || {
            if refreshing() {
                return;
            }
            refreshing.set(true);
            countdown.set(POLL_INTERVAL_SECS);
            let c = client.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&c).await;
                st.refresh_probes(&c).await;
                if let Some(snap) = st.snapshot.data() {
                    push_dynamic_palette(snap);
                }
                store.set(st);
                refreshing.set(false);
            });
        }
    };

    // Register plugin shortcuts and global `r` refresh key handler, plus 1s live countdown & polling.
    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            set_plugin_shortcuts(vec![ShortcutHint {
                keys: "r".to_owned(),
                label: "Refresh reports & live probes".to_owned(),
            }]);

            let client = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.refresh(&client).await;
                st.refresh_probes(&client).await;
                if let Some(snap) = st.snapshot.data() {
                    push_dynamic_palette(snap);
                }
                store.set(st);
            });

            let poll_client = t_init.clone();
            spawn(async move {
                loop {
                    gloo_timers::future::TimeoutFuture::new(1_000).await;
                    if paused() {
                        continue;
                    }
                    let rem = countdown();
                    if rem <= 1 {
                        countdown.set(POLL_INTERVAL_SECS);
                        if !refreshing() {
                            refreshing.set(true);
                            let mut st = store.read().clone();
                            st.refresh(&poll_client).await;
                            st.refresh_probes(&poll_client).await;
                            if let Some(snap) = st.snapshot.data() {
                                push_dynamic_palette(snap);
                            }
                            store.set(st);
                            refreshing.set(false);
                        }
                    } else {
                        countdown.set(rem - 1);
                    }
                }
            });

            halo_plugin::kit::bind_window_keydown(move |key| {
                if key != "r" {
                    return false;
                }
                let busy = match refreshing.try_peek() {
                    Ok(v) => *v,
                    Err(_) => return false,
                };
                if busy {
                    return false;
                }
                let next = refresh_tick.try_peek().ok().map(|v| *v + 1);
                if let Some(next) = next {
                    refresh_tick.set(next);
                    return true;
                }
                false
            });
        }
    });

    let t_key = transport.clone();
    use_effect(move || {
        if refresh_tick() == 0 {
            return;
        }
        if *refreshing.peek() {
            return;
        }
        refreshing.set(true);
        countdown.set(POLL_INTERVAL_SECS);
        let c = t_key.clone();
        spawn(async move {
            let mut st = store.read().clone();
            st.refresh(&c).await;
            st.refresh_probes(&c).await;
            if let Some(snap) = st.snapshot.data() {
                push_dynamic_palette(snap);
            }
            store.set(st);
            refreshing.set(false);
        });
    });

    let current = store.read().clone();
    let is_machine = current.layout == ViewLayout::Machine;

    let (band_title, band_icon) = match (is_machine, section.as_str()) {
        (true, "nest") => ("Nest", "drive"),
        (true, "dump") => ("Dump", "drive"),
        (true, _) => ("Hive", "server"),
        (false, "nest" | "dump") => ("Storage", "drive"),
        (false, _) => ("Servers", "server"),
    };

    let target_entries: Vec<(String, String)> = current
        .snapshot
        .data()
        .map(|s| {
            s.targets
                .iter()
                .map(|(k, t)| (k.clone(), t.kind.clone()))
                .collect()
        })
        .unwrap_or_default();

    let raw_tabs: Vec<(String, String, String, Option<&str>)> = match (is_machine, section.as_str())
    {
        (true, "nest") => vec![
            (
                "overview".into(),
                "Overview".into(),
                "overview".into(),
                None,
            ),
            (
                "shares".into(),
                "Shares".into(),
                "folder".into(),
                Some("shares"),
            ),
            (
                "backups".into(),
                "Backups".into(),
                "history".into(),
                Some("backups"),
            ),
            ("nix".into(), "Nix".into(), "snow".into(), Some("nix")),
            ("disks".into(), "Disks".into(), "disk".into(), Some("disks")),
        ],
        (true, "dump") => {
            let mut v = vec![(
                "overview".into(),
                "Overview".into(),
                "overview".into(),
                None,
            )];
            for (name, kind) in &target_entries {
                let ico = if kind == "restic" {
                    "database"
                } else {
                    "drive"
                };
                v.push((format!("target:{name}"), name.clone(), ico.into(), None));
            }
            v
        }
        (true, _) => vec![
            (
                "overview".into(),
                "Overview".into(),
                "overview".into(),
                None,
            ),
            (
                "containers".into(),
                "Containers".into(),
                "box".into(),
                Some("containers"),
            ),
            (
                "timers".into(),
                "Timers".into(),
                "clock".into(),
                Some("timers"),
            ),
            (
                "sites".into(),
                "Sites".into(),
                "globe".into(),
                Some("sites"),
            ),
            (
                "cache".into(),
                "Cache".into(),
                "database".into(),
                Some("cache"),
            ),
            ("nix".into(), "Nix".into(), "snow".into(), Some("nix")),
            ("disks".into(), "Disks".into(), "disk".into(), Some("disks")),
        ],
        (false, "nest" | "dump") => vec![
            (
                "shares".into(),
                "Shares".into(),
                "folder".into(),
                Some("shares"),
            ),
            (
                "backups".into(),
                "Backups".into(),
                "history".into(),
                Some("backups"),
            ),
            ("dump".into(), "Dump".into(), "drive".into(), None),
            (
                "cache".into(),
                "Cache".into(),
                "database".into(),
                Some("cache"),
            ),
            ("nix".into(), "Nix".into(), "snow".into(), Some("nix")),
            ("disks".into(), "Disks".into(), "disk".into(), Some("disks")),
        ],
        (false, _) => vec![
            (
                "overview".into(),
                "Overview".into(),
                "overview".into(),
                None,
            ),
            (
                "hive-host".into(),
                "hive".into(),
                "server".into(),
                Some("host"),
            ),
            (
                "nest-host".into(),
                "nest".into(),
                "drive".into(),
                Some("host"),
            ),
            (
                "containers".into(),
                "Containers".into(),
                "box".into(),
                Some("containers"),
            ),
            (
                "timers".into(),
                "Timers".into(),
                "clock".into(),
                Some("timers"),
            ),
            (
                "sites".into(),
                "Sites".into(),
                "globe".into(),
                Some("sites"),
            ),
        ],
    };

    let active_sub = if raw_tabs.iter().any(|(k, _, _, _)| k == &subtab()) {
        subtab()
    } else {
        raw_tabs
            .first()
            .map(|(k, _, _, _)| k.clone())
            .unwrap_or_else(|| "overview".to_owned())
    };

    let host_scope: Option<&str> = if is_machine {
        match section.as_str() {
            "hive" => Some("hive"),
            "nest" => Some("nest"),
            "dump" => Some("dump"),
            _ => None,
        }
    } else {
        None
    };

    let band_tabs: Vec<BandTab> = raw_tabs
        .into_iter()
        .map(|(key, label, icon, topic_opt)| {
            let (cnt, cnt_tone) = current
                .snapshot
                .data()
                .and_then(|snap| {
                    if let Some(tn) = key.strip_prefix("target:") {
                        Some(topic_tone(&snap.problems, tn, Some("dump")))
                    } else if key == "hive-host" {
                        Some(topic_tone(&snap.problems, "host", Some("hive")))
                    } else if key == "nest-host" {
                        Some(topic_tone(&snap.problems, "host", Some("nest")))
                    } else {
                        topic_opt.map(|tp| topic_tone(&snap.problems, tp, host_scope))
                    }
                })
                .unwrap_or((0, StatusTone::Ok));
            BandTab {
                active: active_sub == key,
                id: key,
                label,
                icon,
                count: (cnt > 0).then(|| cnt.to_string()),
                tone: cnt_tone,
            }
        })
        .collect();

    let (fail_count, warn_count, reported_str) = if let Some(snap) = current.snapshot.data() {
        let fails = snap
            .problems
            .iter()
            .filter(|p| p.state == StatusTone::Fail && host_scope.is_none_or(|h| p.host == h))
            .count();
        let warns = snap
            .problems
            .iter()
            .filter(|p| p.state == StatusTone::Warn && host_scope.is_none_or(|h| p.host == h))
            .count();
        let mut reps = Vec::new();
        for hname in ["hive", "nest"] {
            if host_scope.is_none_or(|s| s == hname)
                && let Some(Some(h)) = snap.hosts.get(hname)
            {
                let live_t = format_relative_time(h.at, snap.now);
                let slow_t = h
                    .slow_at
                    .filter(|sa| Some(*sa) != h.at)
                    .map(|sa| format!(" / slow {}", format_relative_time(Some(sa), snap.now)))
                    .unwrap_or_default();
                reps.push(format!("{hname} {live_t}{slow_t}"));
            }
        }
        let rep = if reps.is_empty() {
            String::new()
        } else {
            reps.join(" · ")
        };
        (fails, warns, rep)
    } else {
        (0, 0, String::new())
    };

    let (live_label, live_tone) = if let Some(err) = &current.last_refresh_error {
        let short: String = err.chars().take(36).collect();
        (format!("refresh failed: {short}"), StatusTone::Warn)
    } else if refreshing() {
        ("refreshing…".to_owned(), StatusTone::Ok)
    } else if paused() {
        ("paused".to_owned(), StatusTone::None)
    } else {
        (format!("live · {}s", countdown()), StatusTone::Ok)
    };

    let diag_snap = current.snapshot.data().cloned();
    let diag_probes = current.probes.clone();
    let cur_win = window();
    let show_history = matches!(
        active_sub.as_str(),
        "containers" | "cache" | "nix" | "disks" | "shares"
    );
    let mut on_manual_refresh = trigger_refresh.clone();

    rsx! {
        PageBand {
            title: band_title.to_owned(),
            icon: band_icon.to_owned(),
            small: (!reported_str.is_empty()).then_some(reported_str),
            tabs: band_tabs,
            on_tab: move |t: String| subtab.set(t),
            summary: rsx! {
                if fail_count == 0 && warn_count == 0 && current.snapshot.data().is_some() {
                    Badge { label: "Healthy".to_owned(), tone: StatusTone::Ok }
                }
                if fail_count > 0 {
                    Badge { label: format!("{fail_count} failed"), tone: StatusTone::Fail }
                }
                if warn_count > 0 {
                    Badge { label: format!("{warn_count} to review"), tone: StatusTone::Warn }
                }
                LiveStatusPill {
                    label: live_label,
                    active: !paused(),
                    tone: live_tone,
                    on_toggle: move |_| paused.set(!paused()),
                    on_refresh: move |_| on_manual_refresh(),
                }
                if show_history {
                div { class: "seg", role: "group", aria_label: "History time window",
                    for w in TimeWindow::ALL {
                        button {
                            r#type: "button",
                            class: if cur_win == w { "on" } else { "" },
                            aria_pressed: cur_win == w,
                            onclick: move |_| window.set(w),
                            "{w.label()}"
                        }
                    }
                }
                }
                div { class: "seg", role: "group", aria_label: "Group by",
                    button {
                        aria_pressed: is_machine,
                        r#type: "button",
                        class: if is_machine { "on" } else { "" },
                        onclick: move |_| store.write().layout = ViewLayout::Machine,
                        "Machine"
                    }
                    button {
                        r#type: "button",
                        aria_pressed: !is_machine,
                        class: if !is_machine { "on" } else { "" },
                        onclick: move |_| store.write().layout = ViewLayout::Function,
                        "Function"
                    }
                }
                if let Some(snap_for_copy) = diag_snap {
                    button {
                        r#type: "button",
                        class: "ghost small diag-btn",
                        title: "Copy Markdown diagnostics summary",
                        aria_label: "Copy diagnostics",
                        onclick: move |_| {
                            let md = build_diagnostics_markdown(&snap_for_copy, &diag_probes);
                            copy_with_feedback(&md, on_flash, "Diagnostics copied to clipboard");
                        },
                        Icon { name: "copy".to_owned(), size: 13 }
                        span { "Copy diagnostics" }
                    }
                }
            },
        }

        if let Some(err) = &current.last_refresh_error
            && current.snapshot.data().is_some()
        {
            div { class: "flash warn",
                span { "Background refresh failed (showing last good snapshot): {err}" }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| store.write().last_refresh_error = None,
                    "dismiss"
                }
            }
        }

        match &current.snapshot {
            LoadState::Idle | LoadState::Loading => rsx! {
                SkeletonTiles { count: 4 }
                SkeletonRows { count: 6 }
            },
            LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
            LoadState::Ready(snap) => {
                let hive = snap.hosts.get("hive").and_then(|h| h.as_ref());
                let nest = snap.hosts.get("nest").and_then(|h| h.as_ref());
                let hive_sizes = snap.sizes.get("hive").and_then(|s| s.as_ref());
                let nest_sizes = snap.sizes.get("nest").and_then(|s| s.as_ref());

                let scope_hosts: Vec<String> = if is_machine {
                    match section.as_str() {
                        "nest" => vec!["nest".to_owned()],
                        "dump" => vec!["dump".to_owned()],
                        _ => vec!["hive".to_owned()],
                    }
                } else {
                    vec!["hive".to_owned(), "nest".to_owned()]
                };

                match active_sub.as_str() {
                    "hive-host" => render_machine_detail_view("hive", hive, snap.now, host_tone(&snap.problems, "hive")),
                    "nest-host" => render_machine_detail_view("nest", nest, snap.now, host_tone(&snap.problems, "nest")),
                    "containers" => rsx! {
                        ContainersView {
                            snap: snap.clone(),
                            hive: hive.cloned(),
                            sizes: hive_sizes.cloned(),
                            window: cur_win,
                        }
                    },
                    "timers" => rsx! {
                        TimersView {
                            snap: snap.clone(),
                            hosts: scope_hosts,
                        }
                    },
                    "sites" => rsx! {
                        SitesView {
                            hive: hive.cloned(),
                            probes: current.probes.clone(),
                            now: snap.now,
                        }
                    },
                    "cache" => rsx! {
                        CacheView {
                            snap: snap.clone(),
                            hive: hive.cloned(),
                            window: cur_win,
                        }
                    },
                    "nix" => rsx! {
                        NixView {
                            snap: snap.clone(),
                            hosts: scope_hosts,
                            window: cur_win,
                        }
                    },
                    "disks" => rsx! {
                        DisksView {
                            snap: snap.clone(),
                            hosts: scope_hosts,
                            window: cur_win,
                        }
                    },
                    "shares" => rsx! {
                        SharesView {
                            snap: snap.clone(),
                            nest: nest.cloned(),
                            sizes: nest_sizes.cloned(),
                            window: cur_win,
                        }
                    },
                    "backups" => rsx! {
                        BackupsView {
                            snap: snap.clone(),
                            nest: nest.cloned(),
                        }
                    },
                    sub if sub == "dump" || sub.starts_with("target:") || section == "dump" => {
                        let target_filter = sub.strip_prefix("target:").map(str::to_owned);
                        let back_tab = if is_machine { "overview" } else { "dump" };
                        rsx! {
                            DumpView {
                                snap: snap.clone(),
                                target_filter,
                                is_admin,
                                transport: transport.clone(),
                                store,
                                on_select_target: move |tname: String| subtab.set(format!("target:{tname}")),
                                on_back_overview: move |_| subtab.set(back_tab.to_owned()),
                                on_flash,
                            }
                        }
                    }
                    _ => {
                        let show_hive = !is_machine || section != "nest";
                        let show_nest = !is_machine || section == "nest";
                        let hive_containers_up = hive
                            .map(|h| h.containers.iter().filter(|c| c.active.as_deref() == Some("active")).count())
                            .unwrap_or(0);
                        let hive_containers_total = hive.map(|h| h.containers.len()).unwrap_or(0);
                        let hive_sites_total = hive
                            .map(|h| h.certs.iter().filter(|c| c.code.is_some()).count())
                            .unwrap_or(0);
                        let hive_sites_ok = hive
                            .map(|h| h.certs.iter().filter(|c| c.code.is_some_and(|code| (200..500).contains(&code))).count())
                            .unwrap_or(0);
                        let hive_timers_total = hive.map(|h| h.timers.len() + h.inner_timers.len()).unwrap_or(0);
                        let hive_timers_failed = hive
                            .map(|h| {
                                h.timers
                                    .iter()
                                    .chain(h.inner_timers.iter())
                                    .filter(|t| {
                                        t.last.unwrap_or(0) != 0
                                            && t.service.as_ref().is_some_and(|s| {
                                                s.active_state.as_deref() == Some("failed")
                                                    || s.result.as_deref().is_some_and(|r| !r.is_empty() && r != "success" && r != "ok")
                                            })
                                    })
                                    .count()
                            })
                            .unwrap_or(0);
                        let cache_stored: u64 = hive
                            .and_then(|h| h.cache_stats.as_ref())
                            .map(|cs| cs.chunks.iter().filter(|c| c.state == "V").filter_map(|c| c.size).sum())
                            .unwrap_or(0);
                        let hive_pins = hive.map(|h| h.pins.len()).unwrap_or(0);
                        let hive_nix_size = hive.and_then(|h| h.nix_store.as_ref()).and_then(|n| n.size);
                        let nest_shares_cnt = nest_sizes
                            .and_then(|s| s.shares_du.as_ref())
                            .map(|d| d.live.len())
                            .unwrap_or(0);
                        let nest_shares_bytes: u64 = nest_sizes
                            .and_then(|s| s.shares_du.as_ref())
                            .map(|d| d.live.iter().filter_map(|x| x.total).sum())
                            .unwrap_or(0);
                        let nest_snaps_cnt = nest
                            .and_then(|n| n.backups.as_ref())
                            .map(|b| b.snapshots.len())
                            .unwrap_or(0);
                        let nest_nix_size = nest.and_then(|n| n.nix_store.as_ref()).and_then(|n| n.size);

                        let scoped_problems = snap
                            .problems
                            .iter()
                            .filter(|p| {
                                (show_hive && p.host == "hive")
                                    || (show_nest && p.host == "nest")
                                    || (!is_machine && p.host == "dump")
                            })
                            .cloned()
                            .collect();

                        rsx! {
                            div { class: "grid",
                                if show_hive {
                                    {render_machine_tile("hive", hive, snap.now, host_tone(&snap.problems, "hive"))}
                                }
                                if show_hive && hive.is_some() {
                                    div { class: "tile",
                                        h3 { "hive at a glance" }
                                        dl {
                                            dt { "containers" } dd { "{hive_containers_up} of {hive_containers_total} running" }
                                            dt { "sites" } dd { "{hive_sites_ok} of {hive_sites_total} answering" }
                                            dt { "timers" } dd { "{hive_timers_total}, {hive_timers_failed} failed" }
                                            dt { "cache" } dd { "{format_bytes(cache_stored)} · {hive_pins} pins" }
                                            dt { "Nix store" } dd { "{hive_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                        }
                                    }
                                }
                                if show_nest {
                                    {render_machine_tile("nest", nest, snap.now, host_tone(&snap.problems, "nest"))}
                                }
                                if show_nest && (nest.is_some() || nest_sizes.is_some() || !snap.targets.is_empty()) {
                                    div { class: "tile",
                                        h3 { "nest at a glance" }
                                        dl {
                                            if nest_sizes.is_some_and(|s| s.shares_du.is_some()) {
                                                dt { "shares" } dd { "{nest_shares_cnt}, {format_bytes(nest_shares_bytes)}" }
                                            }
                                            if nest.is_some_and(|n| n.backups.is_some()) {
                                                dt { "snapshots" } dd { "{nest_snaps_cnt} on nest" }
                                            }
                                            dt { "dump targets" } dd { "{snap.targets.len()} configured" }
                                            dt { "Nix store" } dd { "{nest_nix_size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                        }
                                    }
                                }
                            }
                            ProblemsSection {
                                all_problems: scoped_problems,
                                store,
                                show_host_chips: !is_machine,
                                on_jump: move |(_host, topic): (String, String)| {
                                    let target = match topic.as_str() {
                                        "containers" | "timers" | "sites" | "cache" | "nix" | "disks" | "shares" | "backups" => topic,
                                        "host" => "overview".to_owned(),
                                        other => format!("target:{other}"),
                                    };
                                    subtab.set(target);
                                },
                            }
                            if show_hive {
                                {render_failed_and_storage_units("hive", hive)}
                            }
                            if show_nest {
                                {render_failed_and_storage_units("nest", nest)}
                            }
                        }
                    }
                }
            }
        }
    }
}

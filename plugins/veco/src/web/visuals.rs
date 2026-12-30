//! Visual & ecosystem views for Veco: Interactive SVG Commit DAG (jj revsets), Language Treemap,
//! 52-week Contribution Heatmap & Pulse, Nix Flake / Cast CI / Bank Pin cards, and Radicle P2P Topology.

use crate::protocol::{
    DailyCount, EvologReport, GitRepoSummary, GraphCommitItem, JjFileConflict, JjOpEntry,
    JjUndoReport, JjUndoReq, RadicleGlobalStatus, RepoEcosystemView, RepoPulse, RepoTab,
    TreemapNode,
};
use crate::state::{LoadState, VecoStore};
use crate::web::{rel_time, render_jj_badges, short_rid};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, SparkPoint, Sparkline, copy_with_feedback},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::HashMap;

const LANE_COLORS: &[&str] = &[
    "var(--accent)",
    "#10b981",
    "#f59e0b",
    "#ec4899",
    "#8b5cf6",
    "#06b6d4",
    "#ef4444",
    "#84cc16",
];

// ---------------------------------------------------------------------------
// Interactive SVG Commit DAG (Metro Graph) + Jujutsu Revset Query Bar
// ---------------------------------------------------------------------------

struct GraphRowLayout {
    lane: usize,
    color: &'static str,
    /// `(from_lane, to_lane, color)` segments drawn from this row to the next row.
    edges_down: Vec<(usize, usize, &'static str)>,
    /// Active pass-through rails `(lane, color)` at this row.
    rails: Vec<(usize, &'static str)>,
}

fn layout_commit_dag(commits: &[GraphCommitItem]) -> (Vec<GraphRowLayout>, usize) {
    let mut active_lanes: Vec<Option<String>> = Vec::new();
    let mut layouts = Vec::with_capacity(commits.len());
    let mut max_lanes = 1usize;

    for c in commits {
        let lane = if let Some(pos) = active_lanes
            .iter()
            .position(|slot| slot.as_deref() == Some(c.sha.as_str()))
        {
            pos
        } else if let Some(empty) = active_lanes.iter().position(Option::is_none) {
            active_lanes[empty] = Some(c.sha.clone());
            empty
        } else {
            active_lanes.push(Some(c.sha.clone()));
            active_lanes.len() - 1
        };

        let color = LANE_COLORS[lane % LANE_COLORS.len()];
        let rails: Vec<(usize, &'static str)> = active_lanes
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|_| (i, LANE_COLORS[i % LANE_COLORS.len()])))
            .collect();

        // Replace current commit slot with first parent (or clear if root/already tracked).
        let mut edges_down: Vec<(usize, usize, &'static str)> = Vec::new();
        active_lanes[lane] = None;

        // Also clear any duplicate lanes pointing to the same commit (merge convergence).
        for (idx, slot) in active_lanes.iter_mut().enumerate() {
            if slot.as_deref() == Some(c.sha.as_str()) {
                *slot = None;
                edges_down.push((idx, lane, LANE_COLORS[idx % LANE_COLORS.len()]));
            }
        }

        for (pi, parent) in c.parents.iter().enumerate() {
            let target_lane = if let Some(existing) = active_lanes
                .iter()
                .position(|s| s.as_deref() == Some(parent.as_str()))
            {
                existing
            } else if pi == 0 && active_lanes[lane].is_none() {
                active_lanes[lane] = Some(parent.clone());
                lane
            } else if let Some(empty) = active_lanes.iter().position(Option::is_none) {
                active_lanes[empty] = Some(parent.clone());
                empty
            } else {
                active_lanes.push(Some(parent.clone()));
                active_lanes.len() - 1
            };
            let ec = if pi == 0 {
                color
            } else {
                LANE_COLORS[target_lane % LANE_COLORS.len()]
            };
            edges_down.push((lane, target_lane, ec));
        }

        while active_lanes.last().is_some_and(Option::is_none) {
            active_lanes.pop();
        }
        max_lanes = max_lanes.max(active_lanes.len().max(lane + 1));
        layouts.push(GraphRowLayout {
            lane,
            color,
            edges_down,
            rails,
        });
    }
    (layouts, max_lanes.min(12))
}

#[component]
pub fn CommitGraphView(
    repo: GitRepoSummary,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let current = store.read().clone();
    let mut revset_in = use_signal(|| current.graph_revset.clone());
    let mut selected_sha = use_signal(|| Option::<String>::None);
    let mut compare_base_sha = use_signal(|| Option::<String>::None);

    let run_revset = {
        let rn = repo.full_name.clone();
        let c = transport.clone();
        move |expr: String| {
            revset_in.set(expr.clone());
            let client = c.clone();
            let rname = rn.clone();
            {
                let mut live = store.write();
                live.graph_revset = expr.trim().to_owned();
                live.graph = LoadState::Loading;
            }
            spawn(async move {
                let res = VecoStore::fetch_graph(&client, &rname, Some("all"), Some(&expr)).await;
                let mut live = store.write();
                if live
                    .active_repo
                    .as_ref()
                    .is_some_and(|r| r.full_name == rname)
                {
                    live.graph = match res {
                        Ok(g) => LoadState::Ready(g),
                        Err(e) => LoadState::Error(e),
                    };
                }
            });
        }
    };

    let presets = [
        ("All", ""),
        ("Stack", "trunk()..heads(all())"),
        ("Heads", "heads(all())"),
        ("Conflicts", "conflicts()"),
        ("Mutable", "mutable()"),
        ("Bookmarks", "bookmarks()"),
    ];

    let commits = current.graph.data().cloned().unwrap_or_default();
    let has_jj = commits.iter().any(|c| c.change_id.is_some());
    let (layouts, max_lanes) = layout_commit_dag(&commits);
    let row_h: f64 = 48.0;
    let lane_w: f64 = 16.0;
    let svg_w: f64 = (max_lanes as f64 * lane_w + 18.0).max(40.0);

    rsx! {
        div { class: "gbox",
            div { class: "gbox-head graph-toolbar",
                div { class: "inline-actions", style: "gap:8px",
                    Icon { name: "branch".to_owned(), size: 15 }
                    strong { "Commit DAG" }
                    if has_jj {
                        Badge { label: "Jujutsu".to_owned(), tone: StatusTone::Ok }
                    }
                    span { class: "mute", "{commits.len()} commits" }
                }
                form {
                    class: "revset-form",
                    onsubmit: {
                        let mut rr = run_revset.clone();
                        move |e| {
                            e.prevent_default();
                            rr(revset_in());
                        }
                    },
                    input {
                        class: "revset-input",
                        placeholder: "jj revset: author(name) & ~merges() | bookmarks()",
                        value: "{revset_in}",
                        oninput: move |e| revset_in.set(e.value()),
                    }
                    button { r#type: "submit", class: "gbtn sm primary", "Filter" }
                }
            }
            div { class: "revset-chips",
                for (lbl, expr) in presets {
                    {
                        let ex = expr.to_owned();
                        let active = current.graph_revset == expr;
                        let mut rr = run_revset.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: if active { "gbtn sm primary" } else { "gbtn sm ghost" },
                                onclick: move |_| rr(ex.clone()),
                                "{lbl}"
                            }
                        }
                    }
                }
                if let Some(base_sha) = compare_base_sha() {
                    span { class: "mute", style: "margin-left:auto",
                        "Compare base: "
                        code { "{&base_sha[..base_sha.len().min(8)]}" }
                        " (click another commit's Compare button)"
                    }
                    button {
                        r#type: "button",
                        class: "gbtn sm ghost",
                        onclick: move |_| compare_base_sha.set(None),
                        "Clear"
                    }
                }
            }

            match &current.graph {
                LoadState::Loading | LoadState::Idle => rsx! {
                    div { class: "gbox-body empty", "Building commit DAG…" }
                },
                LoadState::Error(e) => rsx! {
                    div { class: "gbox-body empty", "{e.message}" }
                },
                LoadState::Ready(_) if commits.is_empty() => rsx! {
                    div { class: "gbox-body empty", "No commits match this revset." }
                },
                LoadState::Ready(_) => rsx! {
                    div { class: "dag-list",
                        for (idx, (c, lay)) in commits.iter().zip(layouts.iter()).enumerate() {
                            {
                                let is_sel = selected_sha().as_deref() == Some(c.sha.as_str());
                                let sha_open = c.sha.clone();
                                let sha_cmp = c.sha.clone();
                                let rn_open = repo.full_name.clone();
                                let rn_cmp = repo.full_name.clone();
                                let c_open = transport.clone();
                                let c_cmp = transport.clone();
                                let cx = 10.0 + (lay.lane as f64) * lane_w;
                                let cy = row_h / 2.0;
                                let is_merge = c.parents.len() > 1;
                                rsx! {
                                    div {
                                        class: if is_sel { "dag-row on" } else { "dag-row" },
                                        key: "{c.sha}-{idx}",
                                        svg {
                                            class: "dag-svg",
                                            width: "{svg_w:.0}",
                                            height: "{row_h:.0}",
                                            view_box: "0 0 {svg_w:.0} {row_h:.0}",
                                            // Pass-through rails from top to bottom.
                                            for (rl, rc) in &lay.rails {
                                                {
                                                    let rx = 10.0 + (*rl as f64) * lane_w;
                                                    if *rl == lay.lane {
                                                        rsx! {
                                                            if idx > 0 {
                                                                line {
                                                                    x1: "{rx:.1}", y1: "0", x2: "{rx:.1}", y2: "{cy:.1}",
                                                                    stroke: "{rc}", stroke_width: "2",
                                                                }
                                                            }
                                                        }
                                                    } else {
                                                        rsx! {
                                                            line {
                                                                x1: "{rx:.1}", y1: "0", x2: "{rx:.1}", y2: "{row_h:.1}",
                                                                stroke: "{rc}", stroke_width: "1.8", opacity: "0.75",
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            // Edges from this commit down to parent lanes.
                                            for (fl, tl, ec) in &lay.edges_down {
                                                {
                                                    let x1 = 10.0 + (*fl as f64) * lane_w;
                                                    let x2 = 10.0 + (*tl as f64) * lane_w;
                                                    if fl == tl {
                                                        rsx! {
                                                            line {
                                                                x1: "{x1:.1}", y1: "{cy:.1}", x2: "{x2:.1}", y2: "{row_h:.1}",
                                                                stroke: "{ec}", stroke_width: "2",
                                                            }
                                                        }
                                                    } else {
                                                        let d = format!(
                                                            "M {x1:.1} {cy:.1} C {x1:.1} {row_h:.1}, {x2:.1} {cy:.1}, {x2:.1} {row_h:.1}"
                                                        );
                                                        rsx! {
                                                            path {
                                                                d: "{d}",
                                                                fill: "none",
                                                                stroke: "{ec}",
                                                                stroke_width: "1.8",
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            circle {
                                                cx: "{cx:.1}",
                                                cy: "{cy:.1}",
                                                r: if is_merge { "5" } else { "4.2" },
                                                fill: if c.is_empty { "var(--bg)" } else { "{lay.color}" },
                                                stroke: "{lay.color}",
                                                stroke_width: "2",
                                            }
                                        }
                                        div { class: "dag-main",
                                            div { class: "dag-title-line",
                                                for rf in &c.refs {
                                                    {
                                                        let cls = match rf.kind.as_str() {
                                                            "tag" => "dag-ref tag",
                                                            "head" => "dag-ref head",
                                                            _ => "dag-ref branch",
                                                        };
                                                        rsx! { span { class: "{cls}", "{rf.name}" } }
                                                    }
                                                }
                                                a {
                                                    class: "dag-msg",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        selected_sha.set(Some(sha_open.clone()));
                                                        let client = c_open.clone();
                                                        let rname = rn_open.clone();
                                                        let s = sha_open.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                                st.active_commit = Some(detail);
                                                                st.active_tab = RepoTab::Commits;
                                                                store.set(st);
                                                            }
                                                        });
                                                    },
                                                    "{c.message}"
                                                }
                                            }
                                            div { class: "dag-meta",
                                                span { "{c.author}" }
                                                span { class: "mute", "· {rel_time(&c.date)}" }
                                            }
                                        }
                                        div { class: "dag-right",
                                            {render_jj_badges(c.change_id.as_deref(), c.change_id_prefix_len, c.is_empty, c.has_conflict, c.divergent)}
                                            code { class: "sha-pill", "{c.short_sha}" }
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm ghost",
                                                title: "Select base/head to compare two commits",
                                                onclick: move |_| {
                                                    if let Some(base) = compare_base_sha() {
                                                        compare_base_sha.set(None);
                                                        let client = c_cmp.clone();
                                                        let rname = rn_cmp.clone();
                                                        let head = sha_cmp.clone();
                                                        store.write().active_tab = RepoTab::Compare;
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            let _ = st.load_compare(&client, &rname, &base, &head).await;
                                                            store.set(st);
                                                        });
                                                    } else {
                                                        compare_base_sha.set(Some(sha_cmp.clone()));
                                                    }
                                                },
                                                if compare_base_sha().is_some() { "Diff" } else { "Base" }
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

// ---------------------------------------------------------------------------
// Interactive Squarified SVG Codebase Treemap
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct LayoutTile {
    name: String,
    path: String,
    kind: String,
    bytes: u64,
    language: String,
    color: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn find_treemap_node<'a>(root: &'a TreemapNode, path: &str) -> &'a TreemapNode {
    if path.is_empty() {
        return root;
    }
    let mut cur = root;
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        if let Some(next) = cur.children.iter().find(|c| c.name == seg) {
            cur = next;
        } else {
            break;
        }
    }
    cur
}

fn slice_and_dice_treemap(
    children: &[TreemapNode],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Vec<LayoutTile> {
    let mut items: Vec<&TreemapNode> = children.iter().filter(|c| c.bytes > 0).collect();
    items.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    let total: u64 = items.iter().map(|i| i.bytes).sum();
    if total == 0 || items.is_empty() || w <= 2.0 || h <= 2.0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(items.len());
    partition_tiles(&items, total as f64, x, y, w, h, &mut out);
    out
}

fn partition_tiles(
    items: &[&TreemapNode],
    total: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    out: &mut Vec<LayoutTile>,
) {
    if items.is_empty() || total <= 0.0 {
        return;
    }
    if items.len() == 1 {
        let n = items[0];
        let color = n.color.clone().unwrap_or_else(|| {
            if n.kind == "dir" {
                "#3b82f6".to_owned()
            } else {
                "#6b7280".to_owned()
            }
        });
        out.push(LayoutTile {
            name: n.name.clone(),
            path: n.path.clone(),
            kind: n.kind.clone(),
            bytes: n.bytes,
            language: n.language.clone().unwrap_or_else(|| {
                if n.kind == "dir" {
                    "Directory".to_owned()
                } else {
                    "File".to_owned()
                }
            }),
            color,
            x,
            y,
            w,
            h,
        });
        return;
    }
    // Split into two balanced halves along the longer axis for clean squarified proportions.
    let half = total / 2.0;
    let mut acc = 0.0;
    let mut split = 1usize;
    for (idx, it) in items.iter().enumerate() {
        acc += it.bytes as f64;
        if acc >= half || idx + 1 == items.len() {
            split = (idx + 1).min(items.len() - 1).max(1);
            break;
        }
    }
    let left_sum: f64 = items[..split].iter().map(|i| i.bytes as f64).sum();
    let right_sum = (total - left_sum).max(0.0);
    let ratio = (left_sum / total).clamp(0.05, 0.95);
    if w >= h {
        let lw = w * ratio;
        partition_tiles(&items[..split], left_sum, x, y, lw, h, out);
        partition_tiles(&items[split..], right_sum, x + lw, y, w - lw, h, out);
    } else {
        let lh = h * ratio;
        partition_tiles(&items[..split], left_sum, x, y, w, lh, out);
        partition_tiles(&items[split..], right_sum, x, y + lh, w, h - lh, out);
    }
}

#[component]
pub fn CodebaseTreemapView(
    repo: GitRepoSummary,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let current = store.read().clone();
    let cur_ref = current
        .active_ref
        .clone()
        .unwrap_or_else(|| repo.default_branch.clone());
    let mut zoom_path = use_signal(String::new);

    match &current.treemap {
        LoadState::Loading | LoadState::Idle => rsx! {
            div { class: "gbox", div { class: "gbox-body empty", "Computing repository treemap…" } }
        },
        LoadState::Error(e) => rsx! {
            div { class: "gbox", div { class: "gbox-body empty", "{e.message}" } }
        },
        LoadState::Ready(tm) => {
            let cur_zoom = zoom_path();
            let active_node = find_treemap_node(&tm.root, &cur_zoom);
            let tiles = slice_and_dice_treemap(&active_node.children, 0.0, 0.0, 960.0, 420.0);
            let crumbs: Vec<String> = cur_zoom
                .split('/')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();

            rsx! {
                div { class: "gbox",
                    div { class: "gbox-head",
                        div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                            Icon { name: "folder".to_owned(), size: 15 }
                            a {
                                href: "#",
                                onclick: move |e| {
                                    e.prevent_default();
                                    zoom_path.set(String::new());
                                },
                                strong { "{repo.name}" }
                            }
                            for (i, seg) in crumbs.iter().enumerate() {
                                {
                                    let target = crumbs[..=i].join("/");
                                    rsx! {
                                        span { class: "mute", "/" }
                                        a {
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                zoom_path.set(target.clone());
                                            },
                                            "{seg}"
                                        }
                                    }
                                }
                            }
                        }
                        span { class: "mute",
                            "{tm.file_count} files · {format_bytes(active_node.bytes)} in view"
                        }
                    }
                    div { class: "gbox-body",
                        if tiles.is_empty() {
                            div { class: "empty", "No files in this directory." }
                        } else {
                            div { class: "treemap-wrap",
                                svg {
                                    class: "treemap-svg",
                                    view_box: "0 0 960 420",
                                    width: "100%",
                                    role: "img",
                                    for tile in &tiles {
                                        {
                                            let is_dir = tile.kind == "dir";
                                            let p = tile.path.clone();
                                            let rn = repo.full_name.clone();
                                            let rf = cur_ref.clone();
                                            let c = transport.clone();
                                            let show_name = tile.w > 54.0 && tile.h > 22.0;
                                            let show_size = tile.w > 70.0 && tile.h > 38.0;
                                            let max_chars = ((tile.w - 10.0) / 7.2).max(3.0) as usize;
                                            let short_name: String = if tile.name.chars().count() > max_chars {
                                                format!("{}…", tile.name.chars().take(max_chars.saturating_sub(1)).collect::<String>())
                                            } else {
                                                tile.name.clone()
                                            };
                                            let label_text = if is_dir { format!("{short_name}/") } else { short_name };
                                            let sz = format_bytes(tile.bytes);
                                            rsx! {
                                                g {
                                                    class: "treemap-tile",
                                                    onclick: move |_| {
                                                        if is_dir {
                                                            zoom_path.set(p.clone());
                                                        } else {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let rref = rf.clone();
                                                            let path = p.clone();
                                                            store.write().active_tab = RepoTab::Code;
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                if let Ok(b) = st.fetch_blob(&client, &rname, Some(&rref), &path).await {
                                                                    st.blob = Some(b);
                                                                    store.set(st);
                                                                }
                                                            });
                                                        }
                                                    },
                                                    title { "{tile.path} ({tile.language}) — {sz}" }
                                                    rect {
                                                        x: "{tile.x + 1.5:.1}",
                                                        y: "{tile.y + 1.5:.1}",
                                                        width: "{(tile.w - 3.0).max(1.0):.1}",
                                                        height: "{(tile.h - 3.0).max(1.0):.1}",
                                                        rx: "4",
                                                        fill: "{tile.color}",
                                                        fill_opacity: if is_dir { "0.35" } else { "0.68" },
                                                        stroke: "var(--bg)",
                                                        stroke_width: "1.5",
                                                    }
                                                    if show_name {
                                                        text {
                                                            x: "{tile.x + 8.0:.1}",
                                                            y: "{tile.y + 18.0:.1}",
                                                            fill: "var(--fg)",
                                                            font_size: "11.5",
                                                            font_weight: if is_dir { "650" } else { "500" },
                                                            "{label_text}"
                                                        }
                                                    }
                                                    if show_size {
                                                        text {
                                                            x: "{tile.x + 8.0:.1}",
                                                            y: "{tile.y + 32.0:.1}",
                                                            fill: "var(--mute)",
                                                            font_size: "10",
                                                            "{sz}"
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

// ---------------------------------------------------------------------------
// 52-Week SVG Contribution Heatmap + Repo Pulse (Sparkline + Punchcard)
// ---------------------------------------------------------------------------

#[component]
pub fn ContributionHeatmapCard(
    title: String,
    daily: Vec<DailyCount>,
    total_commits: Option<u32>,
    current_streak: Option<u32>,
    longest_streak: Option<u32>,
) -> Element {
    let max_c = daily.iter().map(|d| d.count).max().unwrap_or(1).max(1);
    let total = total_commits.unwrap_or_else(|| daily.iter().map(|d| d.count).sum());
    // Pad or slice to 364 days (52 weeks x 7 days).
    let count_map: HashMap<&str, u32> = daily.iter().map(|d| (d.date.as_str(), d.count)).collect();
    let _ = count_map;
    let slice: Vec<DailyCount> = if daily.len() > 364 {
        daily[daily.len() - 364..].to_vec()
    } else {
        daily
    };
    let weeks = slice.len().div_ceil(7).max(1);
    let cell = 11.0;
    let gap = 3.0;
    let step = cell + gap;
    let svg_w = (weeks as f64) * step + 4.0;
    let svg_h = 7.0 * step + 4.0;

    rsx! {
        div { class: "gbox heatmap-card",
            div { class: "gbox-head",
                div { class: "inline-actions", style: "gap:8px",
                    Icon { name: "activity".to_owned(), size: 15 }
                    strong { "{title}" }
                    span { class: "mute", "{total} commits" }
                }
                div { class: "inline-actions mute", style: "gap:10px;font-size:12px",
                    if let Some(cs) = current_streak {
                        span { "Streak: {cs}d" }
                    }
                    if let Some(ls) = longest_streak {
                        span { "Best: {ls}d" }
                    }
                }
            }
            div { class: "gbox-body",
                if slice.is_empty() {
                    div { class: "empty", "No contribution activity recorded in the last year." }
                } else {
                    div { class: "heatmap-scroll",
                        svg {
                            class: "heatmap-svg",
                            width: "{svg_w:.0}",
                            height: "{svg_h:.0}",
                            view_box: "0 0 {svg_w:.0} {svg_h:.0}",
                            role: "img",
                            for (i, d) in slice.iter().enumerate() {
                                {
                                    let col = i / 7;
                                    let row = i % 7;
                                    let x = 2.0 + (col as f64) * step;
                                    let y = 2.0 + (row as f64) * step;
                                    let lvl = if d.count == 0 {
                                        0
                                    } else {
                                        let ratio = (d.count as f64) / (max_c as f64);
                                        if ratio > 0.75 { 4 } else if ratio > 0.45 { 3 } else if ratio > 0.2 { 2 } else { 1 }
                                    };
                                    rsx! {
                                        rect {
                                            class: "hm-cell lvl-{lvl}",
                                            x: "{x:.1}",
                                            y: "{y:.1}",
                                            width: "{cell:.1}",
                                            height: "{cell:.1}",
                                            rx: "2.2",
                                            title { "{d.date}: {d.count} commit(s)" }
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
pub fn RepoPulsePanel(pulse: RepoPulse) -> Element {
    let weekly_pts: Vec<SparkPoint> = pulse
        .weekly
        .iter()
        .enumerate()
        .map(|(i, &n)| SparkPoint {
            label: format!("W{}", i + 1),
            value: n as f64,
            display: format!("{n} commits"),
        })
        .collect();
    let max_punch = pulse
        .punchcard
        .iter()
        .map(|c| c.count)
        .max()
        .unwrap_or(1)
        .max(1);
    let max_author = pulse
        .authors
        .iter()
        .map(|a| a.commits)
        .max()
        .unwrap_or(1)
        .max(1);
    let day_names = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

    rsx! {
        div { class: "pulse-grid",
            ContributionHeatmapCard {
                title: "Contribution Calendar".to_owned(),
                daily: pulse.daily.clone(),
                total_commits: Some(pulse.total_commits),
                current_streak: Some(pulse.current_streak),
                longest_streak: Some(pulse.longest_streak),
            }

            div { class: "pulse-row",
                div { class: "gbox",
                    div { class: "gbox-head",
                        strong { "Weekly Commit Velocity" }
                        span { class: "mute", "{pulse.active_days} active days" }
                    }
                    div { class: "gbox-body",
                        if weekly_pts.len() < 2 {
                            div { class: "empty", "No weekly velocity data yet." }
                        } else {
                            Sparkline {
                                points: weekly_pts,
                                width: 420,
                                height: 72,
                            }
                        }
                    }
                }

                div { class: "gbox",
                    div { class: "gbox-head",
                        strong { "Top Contributors" }
                        span { class: "mute", "{pulse.authors.len()} author(s)" }
                    }
                    div { class: "gbox-body",
                        if pulse.authors.is_empty() {
                            div { class: "empty", "No contributors yet." }
                        } else {
                            div { class: "pulse-authors",
                                for a in pulse.authors.iter().take(8) {
                                    {
                                        let pct = ((a.commits as f64) / (max_author as f64) * 100.0).clamp(4.0, 100.0);
                                        rsx! {
                                            div { class: "pulse-author-row",
                                                div { class: "pulse-author-head",
                                                    strong { "{a.name}" }
                                                    span { class: "mute", "{a.commits} commits" }
                                                }
                                                div { class: "pulse-contrib-bar",
                                                    div { class: "pulse-contrib-fill", style: "width:{pct:.1}%" }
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

            if !pulse.punchcard.is_empty() {
                div { class: "gbox",
                    div { class: "gbox-head",
                        strong { "Commit Punchcard (Day × Hour UTC)" }
                        span { class: "mute", "Peak: {max_punch} commits" }
                    }
                    div { class: "gbox-body",
                        svg {
                            class: "punchcard-svg",
                            view_box: "0 0 680 185",
                            width: "100%",
                            role: "img",
                            for (di, dname) in day_names.iter().enumerate() {
                                text {
                                    x: "4",
                                    y: "{24 + di * 22}",
                                    fill: "var(--mute)",
                                    font_size: "10.5",
                                    "{dname}"
                                }
                            }
                            for h in (0..24).step_by(3) {
                                text {
                                    x: "{48 + h * 26}",
                                    y: "178",
                                    fill: "var(--mute)",
                                    font_size: "10",
                                    text_anchor: "middle",
                                    "{h:02}h"
                                }
                            }
                            for cell in &pulse.punchcard {
                                {
                                    let cx = 48.0 + (cell.hour as f64) * 26.0;
                                    let cy = 20.0 + (cell.day as f64) * 22.0;
                                    let r = 2.0 + ((cell.count as f64) / (max_punch as f64)).sqrt() * 8.0;
                                    let dn = day_names.get(cell.day as usize).copied().unwrap_or("");
                                    rsx! {
                                        circle {
                                            cx: "{cx:.1}",
                                            cy: "{cy:.1}",
                                            r: "{r:.1}",
                                            fill: "var(--accent)",
                                            fill_opacity: "0.78",
                                            title { "{dn} {cell.hour:02}:00 — {cell.count} commits" }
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

// ---------------------------------------------------------------------------
// Pillar 4: Nix Flake Inspector + Cast CI Matrix + Bank Pins Sidebar Cards
// ---------------------------------------------------------------------------

#[component]
pub fn EcosystemSidebarCards(
    repo: GitRepoSummary,
    ecosystem: LoadState<RepoEcosystemView>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut open_flake = use_signal(|| false);
    let mut open_cast = use_signal(|| false);
    let mut open_bank = use_signal(|| false);

    let Some(eco) = ecosystem.data() else {
        return rsx! {};
    };
    let flake_ref = format!("git+https://veco.bresilla.com/{}", repo.full_name);
    let nix_run_cmd = format!("nix run {flake_ref}");

    rsx! {
        if let Some(fl) = &eco.flake {
            {
                let cmd_copy = nix_run_cmd.clone();
                rsx! {
                    section {
                        class: if open_flake() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                        div {
                            class: "sidebar-head sidebar-toggle",
                            onclick: move |_| open_flake.set(!open_flake()),
                            Icon { name: "package".to_owned(), size: 15 }
                            span { class: "sidebar-title", "Nix Flake" }
                            span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                        }
                        div { class: "sidebar-body",
                            if !fl.description.is_empty() {
                                p { class: "repo-description", "{fl.description}" }
                            }
                            div { class: "sidebar-row",
                                span { class: "sidebar-key", "Run" }
                                button {
                                    r#type: "button",
                                    class: "sidebar-copy",
                                    title: "{nix_run_cmd}",
                                    onclick: move |_| {
                                        copy_with_feedback(&cmd_copy, on_flash, "Copied nix run command");
                                    },
                                    span { "nix run" }
                                    Icon { name: "copy".to_owned(), size: 12 }
                                }
                            }
                            for inp in fl.inputs.iter().take(8) {
                                div { class: "sidebar-row",
                                    span { class: "sidebar-key", title: "{inp.source}", "{inp.name}" }
                                    span { class: "sidebar-value", title: "{inp.source} {inp.rev}",
                                        if !inp.rev.is_empty() {
                                            "{inp.rev}"
                                        } else {
                                            "{inp.source}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if !eco.cast_runs.is_empty() {
            {
                let latest_ok = eco
                    .cast_runs
                    .first()
                    .is_some_and(|r| matches!(r.status.as_str(), "succeeded" | "success" | "ok"));
                rsx! {
                    section {
                        class: if open_cast() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                        div {
                            class: "sidebar-head sidebar-toggle",
                            onclick: move |_| open_cast.set(!open_cast()),
                            Icon { name: "activity".to_owned(), size: 15 }
                            span { class: if latest_ok { "sidebar-dot sidebar-dot-ok" } else { "sidebar-dot sidebar-dot-warn" } }
                            span { class: "sidebar-title", "Cast CI" }
                            span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                        }
                        div { class: "sidebar-body",
                            for run in eco.cast_runs.iter().take(4) {
                                {
                                    let tone = match run.status.as_str() {
                                        "succeeded" | "success" | "ok" => StatusTone::Ok,
                                        "failed" | "error" => StatusTone::Fail,
                                        "building" | "running" | "queued" => StatusTone::Warn,
                                        _ => StatusTone::None,
                                    };
                                    let short_c: String = run.commit.chars().take(7).collect();
                                    rsx! {
                                        div { class: "sidebar-row sidebar-link",
                                            Badge { label: run.status.clone(), tone }
                                            a {
                                                class: "sidebar-value",
                                                href: "{run.url}",
                                                target: "_blank",
                                                rel: "noopener",
                                                "{short_c}"
                                            }
                                            span { class: "mute", style: "font-size:11px;flex:none", "{rel_time(&run.started_at)}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if !eco.bank_pins.is_empty() {
            section {
                class: if open_bank() { "sidebar-section" } else { "sidebar-section sidebar-closed" },
                div {
                    class: "sidebar-head sidebar-toggle",
                    onclick: move |_| open_bank.set(!open_bank()),
                    Icon { name: "database".to_owned(), size: 15 }
                    span { class: "sidebar-dot sidebar-dot-ok" }
                    span { class: "sidebar-title", "Bank Pins" }
                    span { class: "sidebar-arrow", Icon { name: "chevron-down".to_owned(), size: 14 } }
                }
                div { class: "sidebar-body",
                    for pin in eco.bank_pins.iter().take(4) {
                        {
                            let sp_copy = pin.store_path.clone();
                            let short_sys = if pin.system.is_empty() {
                                pin.name.clone()
                            } else {
                                pin.system.clone()
                            };
                            rsx! {
                                div { class: "sidebar-row",
                                    span { class: "sidebar-key", title: "{pin.name}", "{short_sys}" }
                                    if !pin.store_path.is_empty() {
                                        button {
                                            r#type: "button",
                                            class: "sidebar-copy",
                                            title: "{pin.store_path}",
                                            onclick: move |_| {
                                                copy_with_feedback(&sp_copy, on_flash, "Copied Nix store path");
                                            },
                                            span { "store path" }
                                            Icon { name: "copy".to_owned(), size: 12 }
                                        }
                                    } else {
                                        span { class: "sidebar-value", "{pin.name}" }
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

// ---------------------------------------------------------------------------
// Pillar 4: Interactive Radicle P2P Topology SVG Graph
// ---------------------------------------------------------------------------

/// Formats a Radicle node ID (`z6Mk...`) cleanly for topology nodes without prepending `rad:`.
pub(crate) fn format_topology_nid(nid: &str) -> String {
    super::short_did(nid)
}

#[component]
pub fn RadicleTopologySvg(
    status: RadicleGlobalStatus,
    published_repos: Vec<GitRepoSummary>,
    #[props(default)] sessions: Vec<crate::protocol::RadiclePeerSessionView>,
    #[props(default)] seeded_repos: Vec<crate::protocol::RadicleSeededRepoView>,
    #[props(default)] on_select_rid: Option<EventHandler<String>>,
) -> Element {
    // Combine live connected peers (inbound/outbound) with configured seed nodes.
    let mut left_nodes: Vec<(String, String, bool, bool)> = Vec::new();
    for s in sessions.iter().take(10) {
        let dir = if s.link == "inbound" { "in" } else { "out" };
        let label = format!("{} ({dir})", super::short_did(&s.nid));
        left_nodes.push((
            label,
            format!("{} @ {}", s.nid, s.addr),
            s.connected,
            s.link == "inbound",
        ));
    }
    for seed in &status.seeds {
        if left_nodes.len() >= 10 {
            break;
        }
        let raw_id = seed.split('@').next().unwrap_or(seed.as_str());
        if left_nodes
            .iter()
            .any(|(_, title, _, _)| title.starts_with(raw_id))
        {
            continue;
        }
        left_nodes.push((super::short_did(raw_id), seed.clone(), false, false));
    }

    // Combine external + local seeded repos when available, else fall back to published_repos.
    let mut right_nodes: Vec<(String, String, bool)> = Vec::new();
    let total_repos_count = if !seeded_repos.is_empty() {
        for r in seeded_repos.iter().take(10) {
            let label = r
                .veco_path
                .clone()
                .or_else(|| r.name.clone())
                .unwrap_or_else(|| short_rid(&r.rid));
            right_nodes.push((label, r.rid.clone(), r.kind == "external_seeded"));
        }
        seeded_repos.len()
    } else {
        for r in published_repos.iter().take(10) {
            let rid = r.radicle_rid.clone().unwrap_or_default();
            right_nodes.push((r.full_name.clone(), rid, false));
        }
        published_repos.len()
    };

    let rows = left_nodes.len().max(right_nodes.len()).max(3);
    let svg_h = ((rows as f64) * 32.0 + 48.0).max(240.0);
    let cx = 460.0;
    let cy = svg_h / 2.0;
    let left_x = 240.0;
    let right_x = 680.0;
    let node_short = status
        .nid
        .as_deref()
        .map(format_topology_nid)
        .unwrap_or_else(|| "local node".to_owned());

    rsx! {
        div { class: "gbox",
            div { class: "gbox-head",
                div { class: "inline-actions", style: "gap:8px",
                    Icon { name: "radicle".to_owned(), size: 15 }
                    strong { "Radicle P2P Topology" }
                    Badge {
                        label: if status.node_online { "online".to_owned() } else { "offline".to_owned() },
                        tone: if status.node_online { StatusTone::Ok } else { StatusTone::Warn },
                    }
                }
                span { class: "mute",
                    "{status.connected_peers} live peer(s) · {total_repos_count} seeded repo(s)"
                }
            }
            div { class: "gbox-body",
                svg {
                    class: "rad-topo-svg",
                    view_box: "0 0 920 {svg_h:.0}",
                    width: "100%",
                    role: "img",
                    for (i, (label, full_title, connected, inbound)) in left_nodes.iter().enumerate() {
                        {
                            let total = left_nodes.len().max(1) as f64;
                            let sy = 28.0 + ((svg_h - 56.0) * ((i as f64 + 0.5) / total));
                            let mid_x = (left_x + cx - 85.0) / 2.0;
                            let d = format!(
                                "M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
                                left_x + 9.0,
                                sy,
                                mid_x,
                                sy,
                                mid_x,
                                cy,
                                cx - 86.0,
                                cy
                            );
                            let stroke_col = if *connected {
                                if *inbound { "var(--ok)" } else { "var(--accent)" }
                            } else {
                                "var(--line-strong)"
                            };
                            let dash = if *connected { "" } else { "4 3" };
                            rsx! {
                                path {
                                    d: "{d}",
                                    fill: "none",
                                    stroke: "{stroke_col}",
                                    stroke_width: if *connected { "1.8" } else { "1.3" },
                                    stroke_dasharray: "{dash}",
                                    opacity: if *connected { "0.9" } else { "0.55" },
                                }
                                circle {
                                    cx: "{left_x:.1}", cy: "{sy:.1}", r: "8",
                                    fill: "var(--panel)", stroke: "{stroke_col}", stroke_width: "1.8",
                                    title { "{full_title}" }
                                }
                                text {
                                    x: "{left_x - 16.0:.1}", y: "{sy + 4.0:.1}",
                                    text_anchor: "end", font_size: "11.5", fill: "var(--fg)",
                                    "{label}"
                                }
                            }
                        }
                    }
                    for (i, (label, rid, is_external)) in right_nodes.iter().enumerate() {
                        {
                            let total = right_nodes.len().max(1) as f64;
                            let ry = 28.0 + ((svg_h - 56.0) * ((i as f64 + 0.5) / total));
                            let rid_short = if rid.is_empty() { String::new() } else { short_rid(rid) };
                            let mid_x = (cx + 85.0 + right_x) / 2.0;
                            let d = format!(
                                "M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
                                cx + 86.0,
                                cy,
                                mid_x,
                                cy,
                                mid_x,
                                ry,
                                right_x - 8.0,
                                ry
                            );
                            let rid_click = rid.clone();
                            let ring_col = if *is_external { "var(--accent)" } else { "var(--ok)" };
                            let disp_label = if label.chars().count() > 26 {
                                format!("{}…", label.chars().take(25).collect::<String>())
                            } else {
                                label.clone()
                            };
                            rsx! {
                                path {
                                    d: "{d}",
                                    fill: "none",
                                    stroke: "var(--line-strong)",
                                    stroke_width: "1.4",
                                }
                                g {
                                    style: if on_select_rid.is_some() && !rid_click.is_empty() { "cursor:pointer" } else { "" },
                                    onclick: move |_| {
                                        if let Some(cb) = on_select_rid
                                            && !rid_click.is_empty()
                                        {
                                            cb.call(rid_click.clone());
                                        }
                                    },
                                    title { "{label} ({rid_short})" }
                                    circle {
                                        cx: "{right_x:.1}", cy: "{ry:.1}", r: "7",
                                        fill: "var(--panel)", stroke: "{ring_col}", stroke_width: "1.8",
                                    }
                                    text {
                                        x: "{right_x + 15.0:.1}", y: "{ry + 4.0:.1}",
                                        text_anchor: "start", font_size: "11.5", fill: "var(--fg)",
                                        "{disp_label}"
                                    }
                                }
                            }
                        }
                    }
                    rect {
                        x: "{cx - 86.0:.1}", y: "{cy - 28.0:.1}",
                        width: "172", height: "56", rx: "10",
                        fill: "var(--raised)",
                        stroke: if status.node_online { "var(--ok)" } else { "var(--warn)" },
                        stroke_width: "2",
                    }
                    text {
                        x: "{cx:.1}", y: "{cy - 5.0:.1}",
                        text_anchor: "middle", font_size: "12.5", font_weight: "700", fill: "var(--fg)",
                        "veco node"
                    }
                    text {
                        x: "{cx:.1}", y: "{cy + 14.0:.1}",
                        text_anchor: "middle", font_size: "10.5", fill: "var(--mute)",
                        "{node_short}"
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Jujutsu Evolution Log (evolog) Drawer & Server Op-Log / Atomic Undo Panel
// ---------------------------------------------------------------------------

#[component]
pub fn JjConflictsCards(conflicts: Vec<JjFileConflict>) -> Element {
    if conflicts.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "gbox", style: "margin-bottom:var(--s3)",
            div { class: "gbox-head",
                span { class: "inline-actions", style: "gap:8px",
                    span { class: "jj-pill conflict", "JJ conflicts" }
                    strong { "Structured N-way Conflicts ({conflicts.len()} file(s))" }
                }
            }
            for conflict in conflicts {
                JjConflictFileCard { key: "{conflict.path}", conflict }
            }
        }
    }
}

#[component]
fn JjConflictFileCard(conflict: JjFileConflict) -> Element {
    let mut tab = use_signal(|| "markers".to_owned());
    rsx! {
        div { class: "gbox-body", style: "border-top:1px solid var(--line)",
            div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap;gap:8px;margin-bottom:8px",
                span { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                    code { "{conflict.path}" }
                    Badge { label: format!("{} base(s)", conflict.bases.len()), tone: StatusTone::None }
                    Badge { label: format!("{} side(s)", conflict.adds.len()), tone: StatusTone::Warn }
                }
                div { class: "seg",
                    button {
                        r#type: "button",
                        class: if tab() == "markers" { "on" } else { "" },
                        onclick: move |_| tab.set("markers".to_owned()),
                        "Markers"
                    }
                    for (idx, b) in conflict.bases.iter().enumerate() {
                        {
                            let key = format!("base:{idx}");
                            let lbl = if b.label.is_empty() { format!("Base {}", idx + 1) } else { b.label.clone() };
                            let is_on = tab() == key;
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: if is_on { "on" } else { "" },
                                    onclick: move |_| tab.set(key.clone()),
                                    "{lbl}"
                                }
                            }
                        }
                    }
                    for (idx, a) in conflict.adds.iter().enumerate() {
                        {
                            let key = format!("add:{idx}");
                            let lbl = if a.label.is_empty() { format!("Side {}", idx + 1) } else { a.label.clone() };
                            let is_on = tab() == key;
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: if is_on { "on" } else { "" },
                                    onclick: move |_| tab.set(key.clone()),
                                    "{lbl}"
                                }
                            }
                        }
                    }
                }
            }
            if tab() == "markers" {
                pre { class: "ws-code", style: "margin:0;overflow:auto;max-height:360px", "{conflict.conflict_markers}" }
            } else if let Some(idx) = tab().strip_prefix("base:").and_then(|s| s.parse::<usize>().ok())
                && let Some(term) = conflict.bases.get(idx)
            {
                if term.absent {
                    div { class: "mute", "(file absent in this base)" }
                } else if term.is_binary {
                    div { class: "mute", "(binary content)" }
                } else {
                    pre { class: "ws-code", style: "margin:0;overflow:auto;max-height:360px", "{term.content.as_deref().unwrap_or_default()}" }
                }
            } else if let Some(idx) = tab().strip_prefix("add:").and_then(|s| s.parse::<usize>().ok())
                && let Some(term) = conflict.adds.get(idx)
            {
                if term.absent {
                    div { class: "mute", "(file deleted on this side)" }
                } else if term.is_binary {
                    div { class: "mute", "(binary content)" }
                } else {
                    pre { class: "ws-code", style: "margin:0;overflow:auto;max-height:360px", "{term.content.as_deref().unwrap_or_default()}" }
                }
            }
        }
    }
}

#[component]
pub fn EvologPanel(
    repo: String,
    change_id: Option<String>,
    rev: Option<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_close: EventHandler<()>,
) -> Element {
    let mut state = use_signal(|| LoadState::<EvologReport>::Loading);
    let mut reload_seq = use_signal(|| 0u64);

    {
        let client = transport.clone();
        use_effect(use_reactive(
            (&repo, &change_id, &rev),
            move |(rname, ch, r)| {
                let _ = reload_seq();
                let c = client.clone();
                state.set(LoadState::Loading);
                spawn(async move {
                    match VecoStore::fetch_jj_evolog(
                        &c,
                        &rname,
                        ch.as_deref(),
                        r.as_deref(),
                        Some(50),
                    )
                    .await
                    {
                        Ok(rep) => state.set(LoadState::Ready(rep)),
                        Err(e) => state.set(LoadState::Error(e)),
                    }
                });
            },
        ));
    }

    rsx! {
        div { class: "gbox", style: "margin-bottom:var(--s3)",
            div { class: "gbox-head",
                span { class: "inline-actions", style: "gap:8px",
                    Icon { name: "history".to_owned(), size: 14 }
                    strong { "Jujutsu Evolution Log" }
                    if let Some(cid) = change_id.as_deref().filter(|s| !s.is_empty()) {
                        {render_jj_badges(Some(cid), None, false, false, false)}
                    }
                }
                div { class: "inline-actions", style: "gap:6px",
                    button {
                        r#type: "button",
                        class: "gbtn sm ghost",
                        onclick: move |_| reload_seq.set(reload_seq() + 1),
                        Icon { name: "refresh".to_owned(), size: 12 }
                        span { "Refresh" }
                    }
                    button {
                        r#type: "button",
                        class: "blob-icon-btn",
                        title: "Close evolution log",
                        onclick: move |_| on_close.call(()),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
            }
            match state() {
                LoadState::Loading | LoadState::Idle => rsx! {
                    div { class: "gbox-body empty", "Loading evolution log…" }
                },
                LoadState::Error(e) => rsx! {
                    div { class: "gbox-body empty", "{e.message}" }
                },
                LoadState::Ready(report) => rsx! {
                    if report.divergent {
                        div { class: "gbox-body", style: "border-bottom:1px solid var(--line);display:flex;align-items:center;gap:8px;flex-wrap:wrap",
                            span { class: "jj-pill divergent", "divergent" }
                            span { "Multiple visible commits share change " code { "{report.change_id}" } ":" }
                            for oid in &report.visible_commits {
                                code { class: "commit-sha", "{oid.chars().take(10).collect::<String>()}" }
                            }
                        }
                    }
                    if report.entries.is_empty() {
                        div { class: "gbox-body empty", "No evolution history recorded for this change." }
                    } else {
                        for entry in &report.entries {
                            {
                                let oid_open = entry.commit_oid.clone();
                                let short = if entry.short_oid.is_empty() {
                                    entry.commit_oid.chars().take(10).collect::<String>()
                                } else {
                                    entry.short_oid.clone()
                                };
                                let op_short: String = entry.operation_id.chars().take(10).collect();
                                let rn = repo.clone();
                                let c = transport.clone();
                                rsx! {
                                    div { class: "gbox-row",
                                        div { style: "display:grid;gap:4px;min-width:0",
                                            div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                a {
                                                    class: "commit-sha",
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        let sha = oid_open.clone();
                                                        spawn(async move {
                                                            let st_snap = store.peek().clone();
                                                            if let Ok(detail) = st_snap.fetch_commit_detail(&client, &rname, &sha).await {
                                                                let mut live = store.write();
                                                                if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname) {
                                                                    live.active_commit = Some(detail);
                                                                    live.active_tab = RepoTab::Commits;
                                                                    live.active_patch_num = None;
                                                                }
                                                            }
                                                        });
                                                    },
                                                    "{short}"
                                                }
                                                span { "{entry.subject}" }
                                                {render_jj_badges(None, None, entry.is_empty, entry.has_conflict, false)}
                                                Badge {
                                                    label: if entry.visible { "visible".to_owned() } else { "hidden".to_owned() },
                                                    tone: if entry.visible { StatusTone::Ok } else { StatusTone::None },
                                                }
                                            }
                                            div { class: "mute", style: "font-size:var(--site-font-tiny);display:flex;gap:8px;flex-wrap:wrap",
                                                if !entry.author.is_empty() {
                                                    span { "{entry.author}" }
                                                }
                                                if !entry.timestamp.is_empty() {
                                                    span { "{rel_time(&entry.timestamp)}" }
                                                }
                                                if !entry.operation_description.is_empty() || !op_short.is_empty() {
                                                    span {
                                                        "op "
                                                        if !op_short.is_empty() {
                                                            code { "{op_short}" }
                                                            " "
                                                        }
                                                        "{entry.operation_description}"
                                                    }
                                                }
                                                if !entry.predecessors.is_empty() {
                                                    span {
                                                        "pred: "
                                                        for p in &entry.predecessors {
                                                            code { style: "margin-right:4px", "{p.chars().take(7).collect::<String>()}" }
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
            }
        }
    }
}

#[component]
pub fn JjOpLogPanel(
    repo: String,
    can_undo: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut ops = use_signal(|| LoadState::<Vec<JjOpEntry>>::Loading);
    let mut preview = use_signal(|| Option::<JjUndoReport>::None);
    let mut busy = use_signal(|| false);
    let mut reload_seq = use_signal(|| 0u64);

    {
        let client = transport.clone();
        use_effect(use_reactive((&repo,), move |(rname,)| {
            let _ = reload_seq();
            let c = client.clone();
            preview.set(None);
            ops.set(LoadState::Loading);
            spawn(async move {
                match VecoStore::fetch_jj_ops(&c, &rname, Some(50)).await {
                    Ok(list) => ops.set(LoadState::Ready(list)),
                    Err(e) => ops.set(LoadState::Error(e)),
                }
            });
        }));
    }

    rsx! {
        if let Some(rep) = preview() {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { class: "inline-actions", style: "gap:8px",
                        Icon { name: "history".to_owned(), size: 14 }
                        strong { "Undo Preview (dry-run)" }
                        Badge { label: "dry-run".to_owned(), tone: StatusTone::Warn }
                    }
                    button {
                        r#type: "button",
                        class: "blob-icon-btn",
                        title: "Dismiss preview",
                        onclick: move |_| preview.set(None),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "mute", style: "margin-bottom:8px;font-size:var(--site-font-small)",
                        "Undoing "
                        code { "{rep.undone_op_id.chars().take(12).collect::<String>()}" }
                        " → restoring "
                        code { "{rep.restored_op_id.chars().take(12).collect::<String>()}" }
                    }
                    if rep.bookmark_changes.is_empty() && rep.tag_changes.is_empty() {
                        div { class: "mute", "No bookmark or tag refs would change." }
                    } else {
                        for delta in &rep.bookmark_changes {
                            div { class: "gbox-row", style: "padding:6px 0",
                                span { class: "inline-actions", style: "gap:6px",
                                    Badge { label: "bookmark".to_owned(), tone: StatusTone::None }
                                    code { "{delta.name}" }
                                }
                                span { class: "inline-actions", style: "gap:6px",
                                    code { "{delta.from_oid.as_deref().map(|s| &s[..s.len().min(8)]).unwrap_or(\"(none)\")}" }
                                    span { class: "mute", "→" }
                                    code { "{delta.to_oid.as_deref().map(|s| &s[..s.len().min(8)]).unwrap_or(\"(deleted)\")}" }
                                }
                            }
                        }
                        for delta in &rep.tag_changes {
                            div { class: "gbox-row", style: "padding:6px 0",
                                span { class: "inline-actions", style: "gap:6px",
                                    Badge { label: "tag".to_owned(), tone: StatusTone::None }
                                    code { "{delta.name}" }
                                }
                                span { class: "inline-actions", style: "gap:6px",
                                    code { "{delta.from_oid.as_deref().map(|s| &s[..s.len().min(8)]).unwrap_or(\"(none)\")}" }
                                    span { class: "mute", "→" }
                                    code { "{delta.to_oid.as_deref().map(|s| &s[..s.len().min(8)]).unwrap_or(\"(deleted)\")}" }
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "gbox",
            div { class: "gbox-head",
                span { class: "inline-actions", style: "gap:8px",
                    Icon { name: "history".to_owned(), size: 15 }
                    strong { "Jujutsu Server Operation Log" }
                }
                button {
                    r#type: "button",
                    class: "gbtn sm ghost",
                    disabled: busy(),
                    onclick: move |_| reload_seq.set(reload_seq() + 1),
                    Icon { name: "refresh".to_owned(), size: 13 }
                    span { "Refresh" }
                }
            }
            match ops() {
                LoadState::Loading | LoadState::Idle => rsx! {
                    div { class: "gbox-body empty", "Loading Jujutsu operation log…" }
                },
                LoadState::Error(e) => rsx! {
                    div { class: "gbox-body empty", "{e.message}" }
                },
                LoadState::Ready(list) if list.is_empty() => rsx! {
                    div { class: "gbox-body empty", "No Jujutsu operations recorded yet." }
                },
                LoadState::Ready(list) => rsx! {
                    for op in list {
                        {
                            let op_id_prev = op.id.clone();
                            let op_id_undo = op.id.clone();
                            let short = if op.short_id.is_empty() {
                                op.id.chars().take(12).collect::<String>()
                            } else {
                                op.short_id.clone()
                            };
                            let rn_p = repo.clone();
                            let rn_u = repo.clone();
                            let c_p = transport.clone();
                            let c_u = transport.clone();
                            rsx! {
                                div { class: "gbox-row",
                                    div { style: "display:grid;gap:4px;min-width:0",
                                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                            code { class: "commit-sha", "{short}" }
                                            b {
                                                if op.description.is_empty() {
                                                    "(no description)"
                                                } else {
                                                    "{op.description}"
                                                }
                                            }
                                        }
                                        div { class: "mute", style: "font-size:var(--site-font-tiny);display:flex;gap:8px;flex-wrap:wrap",
                                            if !op.user.is_empty() {
                                                span {
                                                    "{op.user}"
                                                    if !op.hostname.is_empty() {
                                                        "@{op.hostname}"
                                                    }
                                                }
                                            }
                                            if !op.timestamp.is_empty() {
                                                span { "{rel_time(&op.timestamp)}" }
                                            }
                                            for (bm, oid) in &op.bookmarks {
                                                span { class: "dag-ref branch",
                                                    "{bm}→{oid.chars().take(7).collect::<String>()}"
                                                }
                                            }
                                        }
                                    }
                                    if can_undo {
                                        div { class: "inline-actions", style: "gap:6px",
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm ghost",
                                                disabled: busy(),
                                                onclick: move |_| {
                                                    busy.set(true);
                                                    let client = c_p.clone();
                                                    let rname = rn_p.clone();
                                                    let req = JjUndoReq {
                                                        op_id: Some(op_id_prev.clone()),
                                                        dry_run: true,
                                                    };
                                                    spawn(async move {
                                                        match VecoStore::undo_jj_op(&client, &rname, &req).await {
                                                            Ok(rep) => preview.set(Some(rep)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        busy.set(false);
                                                    });
                                                },
                                                "Preview"
                                            }
                                            ConfirmButton {
                                                label: "Undo".to_owned(),
                                                class: "small danger".to_owned(),
                                                on_confirm: move |_| {
                                                    busy.set(true);
                                                    let client = c_u.clone();
                                                    let rname = rn_u.clone();
                                                    let req = JjUndoReq {
                                                        op_id: Some(op_id_undo.clone()),
                                                        dry_run: false,
                                                    };
                                                    spawn(async move {
                                                        match VecoStore::undo_jj_op(&client, &rname, &req).await {
                                                            Ok(rep) => {
                                                                preview.set(None);
                                                                reload_seq.set(reload_seq() + 1);
                                                                let tag_part = if rep.tag_changes.is_empty() {
                                                                    String::new()
                                                                } else {
                                                                    format!(", {} tag(s)", rep.tag_changes.len())
                                                                };
                                                                on_flash.call(Flash::success(format!(
                                                                    "Undid operation {} ({} bookmark(s){tag_part} updated)",
                                                                    rep.undone_op_id.chars().take(12).collect::<String>(),
                                                                    rep.bookmark_changes.len(),
                                                                )));
                                                                let mut st = store.peek().clone();
                                                                st.reload_active_summary(&client).await;
                                                                let mut live = store.write();
                                                                if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname) {
                                                                    live.active_repo = st.active_repo;
                                                                    live.tree = LoadState::Idle;
                                                                    live.root_entries.clear();
                                                                    live.all_files.clear();
                                                                    live.blob = None;
                                                                    live.blame = None;
                                                                    live.commits = LoadState::Idle;
                                                                    live.active_commit = None;
                                                                    live.graph = LoadState::Idle;
                                                                    live.treemap = LoadState::Idle;
                                                                    live.pulse = LoadState::Idle;
                                                                    live.branches_info = LoadState::Idle;
                                                                    live.tags_info = LoadState::Idle;
                                                                    live.compare = LoadState::Idle;
                                                                    live.patches = LoadState::Idle;
                                                                    live.patch_mergeability = None;
                                                                    live.patch_diff = LoadState::Idle;
                                                                    live.interdiff = LoadState::Idle;
                                                                }
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        busy.set(false);
                                                    });
                                                },
                                            }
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

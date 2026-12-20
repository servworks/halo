//! Dioxus web plugin for `cast` (CI runs, live logs, queues, rules, builders & secrets).

mod build;
mod builders;
mod queues;
mod repos;
mod rules;
mod settings;

use crate::protocol::{FeedEvent, LogStreamEvent, RepoSummary, RunSummary, is_active_status};
use crate::state::CastStore;
use dioxus::prelude::*;
use halo_core::{
    PaletteItem, PaletteKind,
    format::{format_ago_iso, parse_iso_to_epoch},
};
use halo_plugin::{
    kit::{
        BandTab, PageBand, ShortcutHint, SshKeysPanel, page_now_secs, set_palette_items,
        set_plugin_shortcuts,
    },
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone, routes::encode_segment};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

#[derive(Debug, Clone, Copy, Default)]
pub struct CastWebPlugin;

impl HaloWebPlugin for CastWebPlugin {
    fn id(&self) -> &'static str {
        "cast"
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

    fn nav_section<'a>(&self, tab: &'a str) -> &'a str {
        match tab.split(':').next().unwrap_or(tab) {
            "new-repo" | "repo" | "folder" | "refs" | "rules" | "build" | "log" => "repos",
            "new-builder" => "builders",
            "new-secret" => "settings",
            section => section,
        }
    }

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        crate::nav_tabs_for_session(session)
    }

    fn create_tabs(&self, is_admin: bool) -> Vec<(String, String, String)> {
        if !is_admin {
            return Vec::new();
        }
        vec![
            (
                "new-repo".to_owned(),
                "New repository".to_owned(),
                "repo".to_owned(),
            ),
            (
                "new-builder".to_owned(),
                "New builder".to_owned(),
                "cpu".to_owned(),
            ),
            (
                "new-secret".to_owned(),
                "New secret".to_owned(),
                "key".to_owned(),
            ),
        ]
    }

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        let mut tabs = Vec::new();
        if is_admin {
            tabs.push(("settings".to_owned(), "Settings".to_owned()));
        }
        tabs.push(("ssh".to_owned(), "SSH Keys".to_owned()));
        tabs
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let is_admin = host
            .session
            .as_ref()
            .is_some_and(|s| s.is_admin || s.identity.is_admin_for("cast"));
        rsx! {
            CastView {
                transport: host.transport,
                active_tab: host.active_tab,
                on_section: host.on_section,
                nav_seq: host.nav_seq,
                is_admin,
                on_flash,
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RepoTab {
    Builds,
    Refs,
    Rules,
}

#[derive(Clone, PartialEq)]
pub enum RepoRoute {
    Home,
    Owner {
        forge: String,
        owner: String,
    },
    Repo {
        forge: String,
        owner: String,
        name: String,
        tab: RepoTab,
    },
    Build {
        forge: String,
        owner: String,
        name: String,
        run_id: String,
    },
    Log {
        forge: String,
        owner: String,
        name: String,
        run_id: String,
        attr: String,
        job_id: Option<String>,
        is_eval: bool,
    },
}

impl RepoRoute {
    fn section(&self) -> String {
        match self {
            Self::Home => "repos".into(),
            Self::Owner { forge, owner } => format!("folder:{}:{owner}", encode_segment(forge)),
            Self::Repo {
                owner, name, tab, ..
            } => {
                let part = match tab {
                    RepoTab::Rules => "rules",
                    RepoTab::Refs => "refs",
                    RepoTab::Builds => "repo",
                };
                format!("{part}:{owner}/{name}")
            }
            Self::Build {
                owner,
                name,
                run_id,
                ..
            } => format!("build:{run_id}:{owner}/{name}"),
            Self::Log {
                owner,
                name,
                run_id,
                attr,
                job_id,
                ..
            } => format!(
                "log:{run_id}:{}:{owner}/{name}:{}",
                job_id.as_deref().unwrap_or("eval"),
                encode_segment(attr)
            ),
        }
    }

    fn from_section(section: &str, ov: &crate::protocol::CastOverview) -> Option<Self> {
        use crate::protocol::{is_valid_identifier, split_repo};
        use halo_protocol::routes::decode_percent;
        let parts: Vec<_> = section.split(':').collect();
        let full = match parts.as_slice() {
            ["folder", forge, owner] if halo_core::format::validate_namespace_path(owner) => {
                return Some(Self::Owner {
                    forge: decode_percent(forge),
                    owner: (*owner).into(),
                });
            }
            ["repo" | "refs" | "rules", full] | ["build", _, full] | ["log", _, _, full, _] => {
                *full
            }
            ["build", id] => {
                let run = ov.runs.iter().find(|r| r.id == *id)?;
                &ov.repos
                    .iter()
                    .find(|rp| rp.full_name == run.repo || rp.id == run.repo_id)?
                    .full_name
            }
            _ => return None,
        };
        let (owner, name) = split_repo(full)?;
        let repo = ov.repos.iter().find(|r| r.full_name == full);
        let forge = repo
            .map(|r| r.forge.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "pull_based".into());
        let (owner, name) = (owner.to_owned(), name.to_owned());
        match parts.as_slice() {
            [kind @ ("rules" | "refs" | "repo"), _] => Some(Self::Repo {
                forge,
                owner,
                name,
                tab: match *kind {
                    "rules" => RepoTab::Rules,
                    "refs" => RepoTab::Refs,
                    _ => RepoTab::Builds,
                },
            }),
            ["build", id, ..] if is_valid_identifier(id) => Some(Self::Build {
                forge,
                owner,
                name,
                run_id: (*id).into(),
            }),
            ["log", id, job, _, attr] if is_valid_identifier(id) && is_valid_identifier(job) => {
                Some(Self::Log {
                    forge,
                    owner,
                    name,
                    run_id: (*id).into(),
                    attr: decode_percent(attr),
                    job_id: (*job != "eval").then(|| (*job).into()),
                    is_eval: *job == "eval",
                })
            }
            _ => None,
        }
    }
}

pub fn status_tone(status: &str) -> StatusTone {
    match status {
        "succeeded" | "cached" | "reused" | "ready" | "ok" | "published" | "active" => {
            StatusTone::Ok
        }
        "failed" | "error" => StatusTone::Fail,
        "cancelled" | "skipped" | "unneeded" => StatusTone::None,
        "queued" | "evaluating" | "building" | "running" | "publishing" | "interrupted" => {
            StatusTone::Warn
        }
        _ => StatusTone::Warn,
    }
}

pub fn folder_crumbs(owner: &str) -> Vec<(String, String)> {
    let mut crumbs = vec![("home".to_owned(), "Repositories".to_owned())];
    let mut path = String::new();
    for segment in owner.split('/').filter(|s| !s.is_empty()) {
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(segment);
        crumbs.push((format!("folder:{path}"), segment.to_owned()));
    }
    crumbs
}

pub fn run_label(number: Option<i64>, id: &str) -> String {
    if let Some(n) = number {
        format!("#{n}")
    } else if id.len() > 10 {
        format!("#{}", &id[..8])
    } else {
        format!("#{id}")
    }
}

pub fn now_secs() -> i64 {
    let js_now = (web_sys::js_sys::Date::now() / 1000.0) as i64;
    if js_now > 0 { js_now } else { page_now_secs() }
}

pub fn fmt_when(stamp: &str) -> String {
    if stamp.is_empty() {
        return "—".to_owned();
    }
    let rel = format_ago_iso(stamp, now_secs());
    if rel != stamp {
        return rel;
    }
    if stamp.len() >= 16 {
        stamp[..16].replace('T', " ")
    } else {
        stamp.to_owned()
    }
}

pub fn when_next(iso: Option<&str>) -> String {
    let Some(s) = iso.filter(|v| !v.is_empty()) else {
        return "—".to_owned();
    };
    let Some(ts) = parse_iso_to_epoch(s) else {
        return s.to_owned();
    };
    let diff = ts - now_secs();
    if diff <= 0 {
        "now".to_owned()
    } else if diff >= 60 {
        format!("in {}m {}s", diff / 60, diff % 60)
    } else {
        format!("in {diff}s")
    }
}

pub fn duration_sec(start: Option<&str>, end: Option<&str>) -> Option<f64> {
    let s = start.and_then(parse_iso_to_epoch)?;
    let f = end.and_then(parse_iso_to_epoch)?;
    Some((f - s).max(0) as f64)
}

pub fn fmt_secs_compact(sec: i64) -> String {
    let s = sec.max(0);
    if s >= 3600 {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

pub fn fmt_took(start: Option<&str>, end: Option<&str>, active: bool) -> String {
    let s = match start.and_then(parse_iso_to_epoch) {
        Some(v) => v,
        None => return String::new(),
    };
    let f = match end.and_then(parse_iso_to_epoch) {
        Some(v) => v,
        None if active => now_secs(),
        None => return String::new(),
    };
    fmt_secs_compact((f - s).max(0))
}

pub fn plural(n: usize, word: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { word } else { many })
}

pub fn run_version_tag(run: &RunSummary) -> Option<String> {
    run.tag
        .as_deref()
        .or_else(|| run.trigger.as_ref().and_then(|t| t.tag.as_deref()))
        .or_else(|| run.tags.first().map(String::as_str))
        .map(|s| s.strip_prefix("refs/tags/").unwrap_or(s).trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn run_target(run: &RunSummary) -> String {
    if let Some(pr) = run.pr_number {
        format!("PR #{pr}")
    } else {
        run.branch.clone()
    }
}

pub fn short_error(text: &str, limit: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let last_err_idx = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.to_ascii_lowercase().starts_with("error:"))
        .map(|(i, _)| i)
        .next_back();
    let picked: Vec<&str> = match last_err_idx {
        Some(i) => lines[i..(i + 2).min(lines.len())].to_vec(),
        None => vec![lines[lines.len() - 1]],
    };
    let matched: Vec<&str> = picked
        .iter()
        .copied()
        .filter(|l| {
            let low = l.to_ascii_lowercase();
            low.starts_with("error:") || low.starts_with("reason:")
        })
        .collect();
    let msg = if matched.is_empty() {
        picked[0].to_owned()
    } else {
        matched.join(" ")
    };
    if msg.chars().count() <= limit {
        msg
    } else {
        let mut out: String = msg.chars().take(limit.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn repo_band_tabs(
    is_admin: bool,
    active_tab: RepoTab,
    run_count: Option<usize>,
    latest_failed: bool,
) -> Vec<BandTab> {
    let mut tabs = vec![
        BandTab {
            id: "builds".to_owned(),
            label: "Builds".to_owned(),
            icon: "builds".to_owned(),
            count: run_count.filter(|&c| c > 0).map(|c| c.to_string()),
            tone: if latest_failed {
                StatusTone::Fail
            } else {
                StatusTone::None
            },
            active: active_tab == RepoTab::Builds,
        },
        BandTab {
            id: "refs".to_owned(),
            label: "Refs & Inputs".to_owned(),
            icon: "branch".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: active_tab == RepoTab::Refs,
        },
    ];
    if is_admin {
        tabs.push(BandTab {
            id: "rules".to_owned(),
            label: "Rules".to_owned(),
            icon: "settings".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: active_tab == RepoTab::Rules,
        });
    }
    tabs
}

pub fn download_text_file(filename: &str, text: &str) {
    let Some(win) = web_sys::window() else {
        return;
    };
    let Some(doc) = win.document() else {
        return;
    };
    let parts = web_sys::js_sys::Array::new();
    parts.push(&wasm_bindgen::JsValue::from_str(text));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("text/plain;charset=utf-8");
    let Ok(blob) = web_sys::Blob::new_with_str_sequence_and_options(&parts, &opts) else {
        return;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        return;
    };
    if let Ok(el) = doc.create_element("a")
        && let Ok(anchor) = el.dyn_into::<web_sys::HtmlAnchorElement>()
    {
        anchor.set_href(&url);
        anchor.set_download(filename);
        anchor.click();
    }
    let _ = web_sys::Url::revoke_object_url(&url);
}

pub struct ActiveLogStream {
    source: web_sys::EventSource,
    _on_error: Closure<dyn FnMut()>,
    _on_log: Closure<dyn FnMut(web_sys::MessageEvent)>,
}

impl Drop for ActiveLogStream {
    fn drop(&mut self) {
        self.source.close();
    }
}

#[derive(Clone, Default)]
pub struct LogStreamSlot(Rc<RefCell<Option<ActiveLogStream>>>);

impl PartialEq for LogStreamSlot {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl LogStreamSlot {
    pub fn close(&self) {
        self.0.borrow_mut().take();
    }
}

pub fn close_log_stream(mut store: Signal<CastStore>, slot: &LogStreamSlot) {
    slot.close();
    store.write().log_streaming = false;
}

pub fn open_log_stream(
    mut store: Signal<CastStore>,
    slot: &LogStreamSlot,
    kind: &str,
    target_id: String,
) {
    slot.close();
    {
        let mut w = store.write();
        w.active_log_job = Some(target_id.clone());
        w.active_log_kind = Some(kind.to_owned());
        w.log_buffer.clear();
        w.log_streaming = true;
    }
    let url = if kind == "eval" {
        format!(
            "/bff/v1/cast/runs/{}/log/stream",
            encode_segment(&target_id)
        )
    } else {
        format!(
            "/bff/v1/cast/jobs/{}/log/stream",
            encode_segment(&target_id)
        )
    };
    if let Ok(es) = web_sys::EventSource::new(&url) {
        let source = es.clone();
        let on_log = Closure::wrap(Box::new(move |ev: web_sys::MessageEvent| {
            if let Some(text) = ev.data().as_string()
                && let Ok(parsed) = serde_json::from_str::<LogStreamEvent>(&text)
            {
                let is_done = matches!(parsed, LogStreamEvent::Done | LogStreamEvent::Error { .. });
                if let Ok(mut w) = store.try_write() {
                    w.apply_log_event(parsed);
                    if is_done {
                        source.close();
                        w.log_streaming = false;
                    }
                }
                if let Some(doc) = web_sys::window().and_then(|w| w.document())
                    && let Some(el) = doc.get_element_by_id("build-log")
                {
                    el.set_scroll_top(el.scroll_height());
                }
            }
        }) as Box<dyn FnMut(web_sys::MessageEvent)>);
        let _ = es.add_event_listener_with_callback("log", on_log.as_ref().unchecked_ref());
        let source = es.clone();
        let on_error = Closure::wrap(Box::new(move || {
            if source.ready_state() == web_sys::EventSource::CLOSED
                && let Ok(mut w) = store.try_write()
            {
                w.log_streaming = false;
                if w.log_buffer.is_empty() {
                    w.log_buffer = "Log stream closed. Select Follow to reconnect.".into();
                }
            }
        }) as Box<dyn FnMut()>);
        es.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        *slot.0.borrow_mut() = Some(ActiveLogStream {
            _on_error: on_error,
            source: es,
            _on_log: on_log,
        });
    } else {
        let mut w = store.write();
        w.log_streaming = false;
        w.log_buffer = "Could not open log stream.".into();
    }
}

struct ActiveFeedStream {
    source: web_sys::EventSource,
    _on_feed: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _on_error: Closure<dyn FnMut()>,
}

impl Drop for ActiveFeedStream {
    fn drop(&mut self) {
        self.source.close();
    }
}

#[derive(Clone, Default)]
struct FeedStreamSlot(Rc<RefCell<Option<ActiveFeedStream>>>);

impl FeedStreamSlot {
    fn close(&self) {
        self.0.borrow_mut().take();
    }
}

struct ActiveInterval {
    id: i32,
    _cb: Closure<dyn FnMut()>,
}

impl Drop for ActiveInterval {
    fn drop(&mut self) {
        if let Some(win) = web_sys::window() {
            win.clear_interval_with_handle(self.id);
        }
    }
}

#[derive(Clone, Default)]
struct LiveIntervalSlot(Rc<RefCell<Option<ActiveInterval>>>);

impl LiveIntervalSlot {
    fn close(&self) {
        self.0.borrow_mut().take();
    }
}

pub fn repo_runs_for<'a>(repo: &RepoSummary, all_runs: &'a [RunSummary]) -> Vec<&'a RunSummary> {
    if !repo.enabled {
        return Vec::new();
    }
    let mut list: Vec<&RunSummary> = all_runs
        .iter()
        .filter(|r| {
            (!repo.full_name.is_empty() && r.repo == repo.full_name)
                || (!repo.id.is_empty() && r.repo_id == repo.id)
        })
        .collect();
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    list
}

fn build_palette_items(repos: &[RepoSummary], runs: &[RunSummary]) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    for r in repos.iter().take(40) {
        let latest = repo_runs_for(r, runs).first().copied();
        let ver = latest
            .and_then(run_version_tag)
            .or_else(|| r.latest_tag.clone());
        let desc = match (latest, ver) {
            (Some(l), Some(v)) => format!("{} · {} · {}", l.status, v, r.default_branch),
            (Some(l), None) => format!("{} · {}", l.status, r.default_branch),
            (None, Some(v)) => format!("repository · {v} · {}", r.default_branch),
            (None, None) => format!("repository · {}", r.default_branch),
        };
        items.push(PaletteItem {
            id: format!("cast-repo:{}", r.full_name),
            label: r.full_name.clone(),
            description: desc,
            icon: "repo".to_owned(),
            kind: PaletteKind::Entity,
            target: format!("tab:repo:{}", r.full_name),
            is_current: false,
        });
    }
    for run in runs
        .iter()
        .filter(|r| is_active_status(&r.status) || r.status == "failed")
        .take(15)
    {
        let lbl = run_label(run.number, &run.id);
        let repo_label = if run.repo.is_empty() {
            "build".to_owned()
        } else {
            run.repo.clone()
        };
        let desc = match run_version_tag(run) {
            Some(v) => format!("{} · {} · {}", run.status, v, run.branch),
            None => format!("{} · {}", run.status, run.branch),
        };
        items.push(PaletteItem {
            id: format!("cast-build:{}", run.id),
            label: format!("{repo_label} {lbl}"),
            description: desc,
            icon: "builds".to_owned(),
            kind: PaletteKind::Entity,
            target: format!("tab:build:{}", run.id),
            is_current: false,
        });
    }
    items
}

#[component]
pub fn CastView(
    transport: BrowserTransport,
    active_tab: String,
    on_section: EventHandler<String>,
    nav_seq: u64,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(CastStore::default);
    let log_stream = use_hook(LogStreamSlot::default);
    let log_stream_drop = log_stream.clone();
    let feed_stream = use_hook(FeedStreamSlot::default);
    let feed_stream_drop = feed_stream.clone();
    let live_interval = use_hook(LiveIntervalSlot::default);
    let live_interval_drop = live_interval.clone();
    use_drop(move || {
        log_stream_drop.close();
        feed_stream_drop.close();
        live_interval_drop.close();
    });

    let mut loaded = use_signal(|| false);
    let live_enabled = use_signal(|| true);
    let mut feed_tick = use_signal(|| 0u64);
    let mut live_clock = use_signal(|| 0u64);
    let mut sse_reconnect = use_signal(|| 0u64);
    let mut route = use_signal(|| RepoRoute::Home);
    let mut last_nav_seq = use_signal(|| None::<u64>);
    let mut mirrored = use_signal(|| RepoRoute::Home);
    let mut open_add_repo = use_signal(|| false);

    if last_nav_seq() != Some(nav_seq)
        && let Some(ov) = store.read().overview.data()
    {
        last_nav_seq.set(Some(nav_seq));
        open_add_repo.set(active_tab == "new-repo");
        let target = RepoRoute::from_section(&active_tab, ov).unwrap_or(RepoRoute::Home);
        log_stream.close();
        mirrored.set(target.clone());
        route.set(target);
    }
    use_effect(move || {
        let current = route();
        if *mirrored.peek() != current {
            on_section.call(current.section());
            mirrored.set(current);
            open_add_repo.set(false);
        }
    });

    let effective_tab = CastWebPlugin.nav_section(&active_tab).to_owned();

    // Register plugin shortcuts & initial overview load.
    let t_init = transport.clone();
    use_effect(move || {
        set_plugin_shortcuts(vec![
            ShortcutHint {
                keys: "Ctrl+K".to_owned(),
                label: "Jump to repository, active/failed build, or section".to_owned(),
            },
            ShortcutHint {
                keys: "Log Search".to_owned(),
                label: "Use inline search, regex toggle, and Jump to error in Build Log".to_owned(),
            },
        ]);
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_overview(&c).await;
                store.write().overview = st.overview;
            });
        }
    });

    // Keep Ctrl+K dynamic palette updated with repos & recent active/failed builds.
    use_effect(move || {
        let ov_opt = store.read().overview.data().cloned();
        if let Some(ov) = ov_opt {
            set_palette_items(build_palette_items(&ov.repos, &ov.runs));
        }
    });

    // Live `/api/v1/feed` SSE auto-refresh bridge with auto-reconnect.
    let feed_slot = feed_stream.clone();
    use_effect(move || {
        let _reconnect = sse_reconnect();
        if !live_enabled() {
            feed_slot.close();
            return;
        }
        if feed_slot.0.borrow().is_some() {
            return;
        }
        if let Ok(es) = web_sys::EventSource::new("/bff/v1/cast/feed/stream") {
            let on_feed = Closure::wrap(Box::new(move |ev: web_sys::MessageEvent| {
                let should_refresh = ev
                    .data()
                    .as_string()
                    .and_then(|s| serde_json::from_str::<FeedEvent>(&s).ok())
                    .is_some_and(|fe| fe.kind == "update" || fe.kind == "poll");
                if !should_refresh {
                    return;
                }
                let next = feed_tick.try_peek().ok().map(|v| *v + 1);
                if let Some(next) = next {
                    feed_tick.set(next);
                }
            }) as Box<dyn FnMut(web_sys::MessageEvent)>);
            let _ = es.add_event_listener_with_callback("feed", on_feed.as_ref().unchecked_ref());
            let source_err = es.clone();
            let slot_err = feed_slot.clone();
            let on_error = Closure::wrap(Box::new(move || {
                if source_err.ready_state() == web_sys::EventSource::CLOSED {
                    slot_err.close();
                    if let Ok(cur) = sse_reconnect.try_peek().map(|v| *v + 1) {
                        sse_reconnect.set(cur);
                    }
                }
            }) as Box<dyn FnMut()>);
            es.set_onerror(Some(on_error.as_ref().unchecked_ref()));
            *feed_slot.0.borrow_mut() = Some(ActiveFeedStream {
                source: es,
                _on_feed: on_feed,
                _on_error: on_error,
            });
        }
    });

    // Live 1s elapsed-time ticker & resilient periodic refresh (3s when active, 15s when idle).
    let timer_slot = live_interval.clone();
    use_effect(move || {
        if !live_enabled() {
            timer_slot.close();
            return;
        }
        if timer_slot.0.borrow().is_some() {
            return;
        }
        let Some(win) = web_sys::window() else {
            return;
        };
        let mut secs = 0u64;
        let cb = Closure::wrap(Box::new(move || {
            secs = secs.wrapping_add(1);
            let has_active = store.try_peek().ok().is_some_and(|st| {
                st.overview
                    .data()
                    .is_some_and(|ov| ov.runs.iter().any(|r| is_active_status(&r.status)))
                    || st
                        .active_run
                        .data()
                        .is_some_and(|d| is_active_status(&d.run.status))
            });
            if (has_active || secs.is_multiple_of(10))
                && let Ok(next_c) = live_clock.try_peek().map(|v| *v + 1)
            {
                live_clock.set(next_c);
            }
            let poll_every = if has_active { 3 } else { 15 };
            if secs.is_multiple_of(poll_every)
                && let Ok(next_f) = feed_tick.try_peek().map(|v| *v + 1)
            {
                feed_tick.set(next_f);
            }
        }) as Box<dyn FnMut()>);
        if let Ok(id) = win.set_interval_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(),
            1000,
        ) {
            *timer_slot.0.borrow_mut() = Some(ActiveInterval { id, _cb: cb });
        }
    });

    let t_feed = transport.clone();
    let tab_for_feed = effective_tab.clone();
    use_effect(move || {
        if feed_tick() == 0 {
            return;
        }
        let c = t_feed.clone();
        let cur_route = route.peek().clone();
        let cur_tab = tab_for_feed.clone();
        spawn(async move {
            let mut st = store.read().clone();
            st.refresh(&c).await;
            if cur_tab == "builders" && is_admin {
                st.load_builders(&c).await;
            }
            match cur_route {
                RepoRoute::Build { ref run_id, .. } => {
                    st.load_run(&c, run_id.clone()).await;
                }
                RepoRoute::Repo {
                    ref owner,
                    ref name,
                    tab,
                    ..
                } => {
                    let full = format!("{owner}/{name}");
                    st.load_repo_runs(&c, &full, None).await;
                    if tab == RepoTab::Refs {
                        let _ = st.load_repo_refs(&c, &full).await;
                    }
                }
                _ => {}
            }
            let mut current = store.write();
            current.overview = st.overview;
            if cur_tab == "builders" && is_admin {
                current.builders = st.builders;
            }
            if *route.peek() == cur_route {
                match cur_route {
                    RepoRoute::Build { .. } => current.active_run = st.active_run,
                    RepoRoute::Repo {
                        owner, name, tab, ..
                    } => {
                        let full = format!("{owner}/{name}");
                        if let Some(runs) = st.repo_runs.remove(&full) {
                            current.repo_runs.insert(full.clone(), runs);
                        }
                        if tab == RepoTab::Refs
                            && let Some(refs) = st.repo_refs.remove(&full)
                        {
                            current.repo_refs.insert(full, refs);
                        }
                    }
                    _ => {}
                }
            }
        });
    });

    let t_adm = transport.clone();
    use_effect(use_reactive(
        (&is_admin, &effective_tab),
        move |(admin, tab)| {
            if !admin {
                return;
            }
            let client = t_adm.clone();
            if tab == "builders" {
                spawn(async move {
                    let mut st = CastStore::default();
                    st.load_builders(&client).await;
                    store.write().builders = st.builders;
                });
            }
        },
    ));

    if effective_tab == "ssh" {
        return rsx! {
            PageBand {
                title: "SSH Keys".to_owned(),
                icon: "key".to_owned(),
                summary: rsx! { span { "SSH public keys authorized for cast CLI" } },
            }
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    if effective_tab == "builders" {
        return rsx! {
            builders::BuildersPage {
                systems:active_tab=="builders:systems",on_section,
                store,
                transport: transport.clone(),
                is_admin,
                auto_open_add: active_tab=="new-builder",
                on_flash,
            }
        };
    }

    if effective_tab == "settings" || effective_tab == "secrets" {
        return rsx! {
            settings::SettingsPage {
                store,
                transport: transport.clone(),
                is_admin,
                section:if active_tab=="new-secret"||active_tab=="secrets"{"jobs".to_owned()}else{active_tab.strip_prefix("settings:").unwrap_or("overview").to_owned()},
                on_section,
                auto_open_add_secret:active_tab=="new-secret",
                on_flash,
            }
        };
    }

    if effective_tab == "queues" {
        return rsx! {
            queues::QueuesPage {
                section:active_tab.strip_prefix("queues:").unwrap_or("all").to_owned(),
                on_section,
                feed_tick,
                live_clock,
                store,
                transport: transport.clone(),
                is_admin,
                route,
                live_enabled,
                on_flash,
            }
        };
    }

    let view_key = match route() {
        RepoRoute::Home | RepoRoute::Owner { .. } => "browser".into(),
        detail => detail.section(),
    };
    rsx! {
        for key in [view_key]{
            repos::ReposRouter {
                key:"{key}",
                store,
                transport: transport.clone(),
                is_admin,
                route,
                live_enabled,
                live_clock,
                auto_open_add_repo: open_add_repo(),
                log_stream: log_stream.clone(),
                on_flash,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::CastOverview;

    #[test]
    fn nested_cast_pages_round_trip_without_recent_builds() {
        let overview = CastOverview::default();
        for section in [
            "folder:veco:team/tools",
            "repo:team/tools/cli",
            "refs:team/tools/cli",
            "rules:team/tools/cli",
            "build:r-12:team/tools/cli",
            "log:r-12:eval:team/tools/cli:eval",
            "log:r-12:job-4:team/tools/cli:release%3A%3Ax86_64-linux.default",
        ] {
            let target = RepoRoute::from_section(section, &overview).unwrap();
            assert_eq!(target.section(), section);
            assert_eq!(CastWebPlugin.nav_section(section), "repos");
        }
    }

    #[test]
    fn invalid_detail_links_are_not_requests() {
        let overview = CastOverview::default();
        for section in [
            "repo:team//tool",
            "repo:team/../cli",
            "build::team/tool",
            "log:r-1:bad/id:team/tool:attr",
            "folder:veco:../private",
        ] {
            assert!(
                RepoRoute::from_section(section, &overview).is_none(),
                "{section}"
            );
        }
    }
}

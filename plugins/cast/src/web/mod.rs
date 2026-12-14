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

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        crate::nav_tabs_for_session(session)
    }

    fn create_tabs(&self) -> Vec<(String, String, String)> {
        vec![
            (
                "new-repo".to_owned(),
                "Add repository".to_owned(),
                "repo".to_owned(),
            ),
            (
                "new-builder".to_owned(),
                "Add builder".to_owned(),
                "cpu".to_owned(),
            ),
            (
                "new-secret".to_owned(),
                "Add secret".to_owned(),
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

pub fn worst_tone(tones: impl IntoIterator<Item = StatusTone>) -> StatusTone {
    let mut best = StatusTone::Ok;
    let mut best_rank = -1i8;
    let rank = |t: StatusTone| match t {
        StatusTone::Ok | StatusTone::None => 0,
        StatusTone::Warn => 1,
        StatusTone::Fail => 2,
    };
    for t in tones {
        let r = rank(t);
        if r > best_rank {
            best_rank = r;
            best = t;
        }
    }
    if best_rank < 0 { StatusTone::Ok } else { best }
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
    let mut tabs = vec![BandTab {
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
    }];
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
        let on_log = Closure::wrap(Box::new(move |ev: web_sys::MessageEvent| {
            if let Some(text) = ev.data().as_string()
                && let Ok(parsed) = serde_json::from_str::<LogStreamEvent>(&text)
            {
                let is_done = matches!(parsed, LogStreamEvent::Done | LogStreamEvent::Error { .. });
                if let Ok(mut w) = store.try_write() {
                    w.apply_log_event(parsed);
                    if is_done {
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
        *slot.0.borrow_mut() = Some(ActiveLogStream {
            source: es,
            _on_log: on_log,
        });
    }
}

struct ActiveFeedStream {
    source: web_sys::EventSource,
    _on_feed: Closure<dyn FnMut(web_sys::MessageEvent)>,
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

pub fn repo_tone_for(repo: &RepoSummary, all_runs: &[RunSummary]) -> StatusTone {
    if !repo.enabled {
        return StatusTone::None;
    }
    repo_runs_for(repo, all_runs)
        .first()
        .map(|r| status_tone(&r.status))
        .unwrap_or(StatusTone::None)
}

fn build_palette_items(repos: &[RepoSummary], runs: &[RunSummary]) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    for r in repos.iter().take(40) {
        let latest = repo_runs_for(r, runs).first().copied();
        let desc = match latest {
            Some(l) => format!("{} · {}", l.status, r.default_branch),
            None => format!("repository · {}", r.default_branch),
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
        items.push(PaletteItem {
            id: format!("cast-build:{}", run.id),
            label: format!("{repo_label} {lbl}"),
            description: format!("{} · {}", run.status, run.branch),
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
    nav_seq: u64,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(CastStore::default);
    let log_stream = use_hook(LogStreamSlot::default);
    let log_stream_drop = log_stream.clone();
    let feed_stream = use_hook(FeedStreamSlot::default);
    let feed_stream_drop = feed_stream.clone();
    use_drop(move || {
        log_stream_drop.close();
        feed_stream_drop.close();
    });

    let mut loaded = use_signal(|| false);
    let mut queues_loaded = use_signal(|| false);
    let mut admin_loaded = use_signal(|| false);
    let live_enabled = use_signal(|| true);
    let mut feed_tick = use_signal(|| 0u64);
    let mut route = use_signal(|| RepoRoute::Home);
    let mut local_tab_override = use_signal(|| Option::<String>::None);
    let mut last_nav_seq = use_signal(|| nav_seq);
    let mut open_add_repo = use_signal(|| false);
    let mut open_add_builder = use_signal(|| false);
    let mut open_add_secret = use_signal(|| false);

    // Handle top-level nav / palette / header "+" create transitions.
    if last_nav_seq() != nav_seq {
        last_nav_seq.set(nav_seq);
        local_tab_override.set(None);
        open_add_repo.set(false);
        open_add_builder.set(false);
        open_add_secret.set(false);
        close_log_stream(store, &log_stream);

        if active_tab == "new-repo" {
            open_add_repo.set(true);
            route.set(RepoRoute::Home);
        } else if active_tab == "new-builder" {
            open_add_builder.set(true);
            route.set(RepoRoute::Home);
        } else if active_tab == "new-secret" {
            open_add_secret.set(true);
            route.set(RepoRoute::Home);
        } else if let Some(full_repo) = active_tab.strip_prefix("repo:") {
            if let Some((owner, name)) = full_repo.split_once('/') {
                let forge = store
                    .read()
                    .overview
                    .data()
                    .and_then(|ov| ov.repos.iter().find(|r| r.full_name == full_repo))
                    .map(|r| {
                        if r.forge.is_empty() {
                            "pull_based".to_owned()
                        } else {
                            r.forge.clone()
                        }
                    })
                    .unwrap_or_else(|| "pull_based".to_owned());
                route.set(RepoRoute::Repo {
                    forge,
                    owner: owner.to_owned(),
                    name: name.to_owned(),
                    tab: RepoTab::Builds,
                });
            }
        } else if let Some(run_id) = active_tab.strip_prefix("build:") {
            let rid = run_id.to_owned();
            let (forge, owner, name) = store
                .read()
                .overview
                .data()
                .and_then(|ov| {
                    let run = ov.runs.iter().find(|r| r.id == rid)?;
                    let repo = ov
                        .repos
                        .iter()
                        .find(|rp| rp.full_name == run.repo || rp.id == run.repo_id)?;
                    let f = if repo.forge.is_empty() {
                        "pull_based".to_owned()
                    } else {
                        repo.forge.clone()
                    };
                    Some((f, repo.owner.clone(), repo.name.clone()))
                })
                .unwrap_or_else(|| {
                    (
                        "pull_based".to_owned(),
                        "cast".to_owned(),
                        "build".to_owned(),
                    )
                });
            route.set(RepoRoute::Build {
                forge,
                owner,
                name,
                run_id: rid.clone(),
            });
            let c = transport.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_run(&c, rid).await;
                store.set(st);
            });
        } else {
            route.set(RepoRoute::Home);
        }
    }

    let mapped_tab = match active_tab.as_str() {
        "new-repo" => "repos".to_owned(),
        "new-builder" => "builders".to_owned(),
        "new-secret" => "settings".to_owned(),
        t if t.starts_with("repo:") || t.starts_with("build:") => "repos".to_owned(),
        other => other.to_owned(),
    };
    let effective_tab = local_tab_override().unwrap_or(mapped_tab);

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
                store.set(st);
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

    // Live `/api/v1/feed` SSE auto-refresh bridge.
    let feed_slot = feed_stream.clone();
    use_effect(move || {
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
            *feed_slot.0.borrow_mut() = Some(ActiveFeedStream {
                source: es,
                _on_feed: on_feed,
            });
        }
    });

    let t_feed = transport.clone();
    use_effect(move || {
        if feed_tick() == 0 {
            return;
        }
        let c = t_feed.clone();
        let cur_route = route.peek().clone();
        spawn(async move {
            let mut st = store.read().clone();
            st.refresh(&c).await;
            match cur_route {
                RepoRoute::Build { ref run_id, .. } => {
                    st.load_run(&c, run_id.clone()).await;
                }
                RepoRoute::Repo {
                    ref owner,
                    ref name,
                    ..
                } => {
                    let full = format!("{owner}/{name}");
                    st.load_repo_runs(&c, &full, None).await;
                }
                _ => {}
            }
            store.set(st);
        });
    });

    let t_q = transport.clone();
    let eff_for_q = effective_tab.clone();
    use_effect(move || {
        if eff_for_q == "queues" && !queues_loaded() {
            queues_loaded.set(true);
            let c = t_q.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_queues(&c).await;
                store.set(st);
            });
        }
    });

    let t_adm = transport.clone();
    use_effect(move || {
        if is_admin && !admin_loaded() {
            admin_loaded.set(true);
            let c = t_adm.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_builders(&c).await;
                st.load_daemon_secrets(&c).await;
                st.load_secrets(&c, None).await;
                st.load_pins(&c).await;
                st.load_metrics(&c).await;
                store.set(st);
            });
        }
    });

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
                store,
                transport: transport.clone(),
                is_admin,
                auto_open_add: open_add_builder(),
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
                auto_open_add_secret: open_add_secret(),
                on_flash,
            }
        };
    }

    if effective_tab == "queues" {
        return rsx! {
            queues::QueuesPage {
                store,
                transport: transport.clone(),
                is_admin,
                route,
                local_tab_override,
                live_enabled,
                log_stream: log_stream.clone(),
                on_flash,
            }
        };
    }

    rsx! {
        repos::ReposRouter {
            store,
            transport: transport.clone(),
            is_admin,
            route,
            live_enabled,
            auto_open_add_repo: open_add_repo(),
            log_stream: log_stream.clone(),
            on_flash,
        }
    }
}

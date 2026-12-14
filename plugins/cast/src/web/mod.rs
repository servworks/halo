//! Dioxus web plugin for `cast` (CI runs, live logs, queues, rules, builders & secrets).

mod build;
mod builders;
mod queues;
mod repos;
mod rules;
mod settings;

use crate::protocol::{LogStreamEvent, RepoSummary, RunSummary};
use crate::state::CastStore;
use dioxus::prelude::*;
use halo_core::format::{format_ago_iso, parse_iso_to_epoch};
use halo_plugin::{
    kit::{BandTab, PageBand, SshKeysPanel, page_now_secs},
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

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        if is_admin {
            vec![
                ("settings".to_owned(), "Settings".to_owned()),
                ("ssh".to_owned(), "SSH Keys".to_owned()),
            ]
        } else {
            Vec::new()
        }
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
        "succeeded" | "cached" | "ready" | "ok" | "published" | "active" => StatusTone::Ok,
        "failed" | "error" => StatusTone::Fail,
        "cancelled" | "skipped" => StatusTone::None,
        "queued" | "evaluating" | "building" | "running" | "publishing" => StatusTone::Warn,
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
    let sec = (f - s).max(0);
    if sec >= 60 {
        format!("{}m {}s", sec / 60, sec % 60)
    } else {
        format!("{sec}s")
    }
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

#[component]
pub fn Sparkline(values: Vec<Option<f64>>) -> Element {
    let clean: Vec<f64> = values
        .into_iter()
        .flatten()
        .filter(|v| v.is_finite())
        .collect();
    if clean.len() < 2 {
        return rsx! { span { class: "mute", "—" } };
    }
    let width = 110.0f64;
    let height = 22.0f64;
    let low = clean.iter().copied().fold(f64::INFINITY, f64::min);
    let high = clean.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = if (high - low).abs() < f64::EPSILON {
        1.0
    } else {
        high - low
    };
    let step = width / ((clean.len() - 1) as f64);
    let points: String = clean
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = (i as f64) * step;
            let y = height - 2.0 - ((*v - low) / span) * (height - 4.0);
            format!("{x:.1},{y:.1}")
        })
        .collect::<Vec<_>>()
        .join(" ");
    rsx! {
        svg {
            class: "spark",
            width: "110",
            height: "22",
            view_box: "0 0 110 22",
            polyline { points: "{points}" }
        }
    }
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
                store.write().apply_log_event(parsed);
                if let Some(doc) = web_sys::window().and_then(|w| w.document())
                    && let Some(el) = doc.get_element_by_id("build-log")
                {
                    el.set_scroll_top(el.scroll_height());
                }
                if is_done {
                    store.write().log_streaming = false;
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
    use_drop(move || {
        log_stream_drop.close();
    });

    let mut loaded = use_signal(|| false);
    let mut queues_loaded = use_signal(|| false);
    let mut admin_loaded = use_signal(|| false);
    let mut route = use_signal(|| RepoRoute::Home);
    let mut local_tab_override = use_signal(|| Option::<String>::None);
    let mut last_nav_seq = use_signal(|| nav_seq);

    if last_nav_seq() != nav_seq {
        last_nav_seq.set(nav_seq);
        local_tab_override.set(None);
        route.set(RepoRoute::Home);
        close_log_stream(store, &log_stream);
    }

    let effective_tab = local_tab_override().unwrap_or_else(|| active_tab.clone());

    let t_init = transport.clone();
    use_effect(move || {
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
            log_stream: log_stream.clone(),
            on_flash,
        }
    }
}

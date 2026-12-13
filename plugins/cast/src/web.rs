//! Dioxus web plugin for `cast` (CI runs, live SSE log streaming, builders & secrets).

use crate::protocol::{LogStreamEvent, PutSecretReq, RepoSummary, RunSummary, TriggerRunReq};
use crate::state::{CastStore, LoadState};
use dioxus::prelude::*;
use halo_core::format::{format_ago_iso, format_duration_between};
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, SshKeysPanel, StatusDot, page_now_secs},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone, routes::encode_segment};
use std::cell::RefCell;
use std::collections::BTreeMap;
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
        let is_admin = session.is_some_and(|s| s.is_admin);
        crate::manifest()
            .nav
            .into_iter()
            .filter(|n| is_admin || n.id != "builders")
            .map(|n| (n.id, n.label))
            .collect()
    }

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        if is_admin {
            vec![
                ("secrets".to_owned(), "Settings".to_owned()),
                ("ssh".to_owned(), "SSH Keys".to_owned()),
            ]
        } else {
            Vec::new()
        }
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let is_admin = host.session.as_ref().is_some_and(|s| s.is_admin);
        rsx! {
            CastView {
                transport: host.transport,
                active_tab: host.active_tab,
                is_admin,
                on_flash,
            }
        }
    }
}

fn status_tone(status: &str) -> StatusTone {
    match status {
        "succeeded" | "cached" | "ready" | "ok" | "published" => StatusTone::Ok,
        "failed" | "error" => StatusTone::Fail,
        "queued" | "evaluating" | "building" | "running" | "publishing" => StatusTone::Warn,
        _ => StatusTone::None,
    }
}

fn is_active_status(status: &str) -> bool {
    matches!(
        status,
        "queued" | "evaluating" | "building" | "running" | "publishing"
    )
}

fn worst_tone(tones: impl IntoIterator<Item = StatusTone>) -> StatusTone {
    let mut best = StatusTone::None;
    let rank = |t: StatusTone| match t {
        StatusTone::None => 0,
        StatusTone::Ok => 1,
        StatusTone::Warn => 2,
        StatusTone::Fail => 3,
    };
    for t in tones {
        if rank(t) > rank(best) {
            best = t;
        }
    }
    best
}

fn run_label(number: Option<i64>, id: &str) -> String {
    if let Some(n) = number {
        format!("#{n}")
    } else if id.len() > 10 {
        format!("#{}", &id[..8])
    } else {
        format!("#{id}")
    }
}

fn fmt_when(stamp: &str) -> String {
    if stamp.is_empty() {
        return "—".to_owned();
    }
    let rel = format_ago_iso(stamp, page_now_secs());
    if rel != stamp {
        return rel;
    }
    if stamp.len() >= 16 {
        stamp[..16].replace('T', " ")
    } else {
        stamp.to_owned()
    }
}

fn plural(n: usize, word: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { word } else { many })
}

struct ActiveLogStream {
    source: web_sys::EventSource,
    _on_log: Closure<dyn FnMut(web_sys::MessageEvent)>,
}

impl Drop for ActiveLogStream {
    fn drop(&mut self) {
        self.source.close();
    }
}

fn open_log_stream(
    mut store: Signal<CastStore>,
    slot: &Rc<RefCell<Option<ActiveLogStream>>>,
    job_id: String,
) {
    slot.borrow_mut().take();
    {
        let mut w = store.write();
        w.active_log_job = Some(job_id.clone());
        w.log_buffer.clear();
        w.log_streaming = true;
    }
    let url = format!("/bff/v1/cast/jobs/{}/log/stream", encode_segment(&job_id));
    if let Ok(es) = web_sys::EventSource::new(&url) {
        let on_log = Closure::wrap(Box::new(move |ev: web_sys::MessageEvent| {
            if let Some(text) = ev.data().as_string()
                && let Ok(parsed) = serde_json::from_str::<LogStreamEvent>(&text)
            {
                store.write().apply_log_event(parsed);
            }
        }) as Box<dyn FnMut(web_sys::MessageEvent)>);
        let _ = es.add_event_listener_with_callback("log", on_log.as_ref().unchecked_ref());
        *slot.borrow_mut() = Some(ActiveLogStream {
            source: es,
            _on_log: on_log,
        });
    }
}

#[derive(Clone, PartialEq)]
enum RepoRoute {
    Home,
    Owner(String),
    Repo(String),
    Build(String, String),
}

#[component]
pub fn CastView(
    transport: BrowserTransport,
    active_tab: String,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(CastStore::default);
    let log_stream = use_hook(|| Rc::new(RefCell::new(None::<ActiveLogStream>)));
    let log_stream_drop = log_stream.clone();
    use_drop(move || {
        log_stream_drop.borrow_mut().take();
    });
    let mut loaded = use_signal(|| false);
    let mut admin_loaded = use_signal(|| false);
    let mut route = use_signal(|| RepoRoute::Home);
    let mut trig_repo = use_signal(String::new);
    let mut trig_branch = use_signal(String::new);
    let mut sec_name = use_signal(String::new);
    let mut sec_val = use_signal(String::new);
    let mut sec_repo = use_signal(String::new);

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

    let t_adm = transport.clone();
    use_effect(move || {
        if is_admin && !admin_loaded() {
            admin_loaded.set(true);
            let c = t_adm.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_builders(&c).await;
                st.load_secrets(&c, None).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();

    if active_tab == "ssh" {
        return rsx! {
            PageBand {
                title: "SSH Keys".to_owned(),
                icon: "key".to_owned(),
                summary: rsx! { span { "SSH public keys authorized for cast CLI" } },
            }
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    if active_tab == "builders" {
        let b_count = current
            .builders
            .data()
            .map(|b| b.builders.len())
            .unwrap_or(0);
        return rsx! {
            PageBand {
                title: "Builders".to_owned(),
                icon: "server".to_owned(),
                summary: rsx! { span { "{b_count} configured builders" } },
            }
            if !is_admin {
                div { class: "card empty", "Sign in as a cast admin to manage builders." }
            } else if let Some(bstate) = current.builders.data() {
                if bstate.builders.is_empty() {
                    div { class: "card empty", "No remote builders configured." }
                } else {
                    div { class: "grid",
                        for b in &bstate.builders {
                            {
                                let bn_check = b.name.clone();
                                let bn_key = b.name.clone();
                                let c1 = transport.clone();
                                let c2 = transport.clone();
                                let tone = if !b.enabled {
                                    StatusTone::None
                                } else if b.last_error.is_some() {
                                    StatusTone::Fail
                                } else {
                                    StatusTone::Ok
                                };
                                let cls = format!("tile {}", tone.css_class());
                                rsx! {
                                    div { class: "{cls}",
                                        h3 {
                                            StatusDot { tone }
                                            "{b.name}"
                                            Badge { label: if b.enabled { "enabled" } else { "off" }, tone }
                                        }
                                        dl {
                                            dt { "ssh" }
                                            dd { code { "{b.user}@{b.address}" } }
                                            dt { "systems" }
                                            dd { "{b.systems.join(\", \")}" }
                                            dt { "capacity" }
                                            dd { "{b.jobs} jobs · speed {b.speed}" }
                                            if let Some(err) = &b.last_error {
                                                dt { "error" }
                                                dd { class: "bad", "{err}" }
                                            }
                                        }
                                        div { class: "foot",
                                            div { class: "actions",
                                                button {
                                                    r#type: "button",
                                                    class: "ghost small",
                                                    onclick: move |_| {
                                                        let c = c1.clone();
                                                        let name = bn_check.clone();
                                                        spawn(async move {
                                                            let st = store.read().clone();
                                                            match st.check_builder(&c, &name).await {
                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                        });
                                                    },
                                                    "Check"
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "ghost small",
                                                    onclick: move |_| {
                                                        let c = c2.clone();
                                                        let name = bn_key.clone();
                                                        spawn(async move {
                                                            let st = store.read().clone();
                                                            match st.refresh_hostkey(&c, &name).await {
                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                        });
                                                    },
                                                    "Refresh hostkey"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !bstate.systems.is_empty() {
                    section { class: "set",
                        h3 { "System assignments" }
                        div {
                            table {
                                thead { tr { th { "system" } th { "builder" } } }
                                tbody {
                                    for sa in &bstate.systems {
                                        tr {
                                            td { code { "{sa.system}" } }
                                            td { b { "{sa.builder_name}" } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                div { class: "card mute", "Loading builders…" }
            }
        };
    }

    if active_tab == "secrets" {
        let s_count = current.secrets.data().map(|s| s.len()).unwrap_or(0);
        return rsx! {
            PageBand {
                title: "Settings".to_owned(),
                icon: "settings".to_owned(),
                summary: rsx! { span { "{s_count} saved job secrets" } },
            }
            details { class: "reveal",
                summary {
                    Icon { name: "plus".to_owned(), size: 15 }
                    "Add job secret"
                }
                div { class: "panel",
                    div { class: "stack",
                        div { class: "fields",
                            label { "name" }
                            input { placeholder: "SIGNING_KEY", value: "{sec_name}", oninput: move |e| sec_name.set(e.value()) }
                            label { "repo (optional)" }
                            input { placeholder: "org/team/repo", value: "{sec_repo}", oninput: move |e| sec_repo.set(e.value()) }
                            label { "value" }
                            input { r#type: "password", value: "{sec_val}", oninput: move |e| sec_val.set(e.value()) }
                        }
                        div { class: "actions",
                            {
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let repo = Some(sec_repo()).filter(|s| !s.trim().is_empty());
                                            let req = PutSecretReq { name: sec_name(), value: sec_val(), repo };
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.put_secret(&client, req).await {
                                                    Ok(res) => {
                                                        sec_name.set(String::new());
                                                        sec_val.set(String::new());
                                                        on_flash.call(Flash::success(res.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Save secret"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(secs) = current.secrets.data() {
                section { class: "set",
                    h3 { "Secrets" span { class: "note", "{secs.len()} stored" } }
                    div {
                        if secs.is_empty() {
                            div { class: "empty", "No job secrets stored yet." }
                        } else {
                            table {
                                thead { tr { th { "name" } th { "scope" } th { "updated" } th { "" } } }
                                tbody {
                                    for s in secs {
                                        {
                                            let sname = s.name.clone();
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
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.delete_secret(&client, &name, None).await {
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
        };
    }

    if active_tab == "queues" {
        let active_runs: Vec<RunSummary> = current
            .overview
            .data()
            .map(|ov| {
                ov.runs
                    .iter()
                    .filter(|r| is_active_status(&r.status))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        return rsx! {
            PageBand {
                title: "Queues".to_owned(),
                icon: "builds".to_owned(),
                summary: rsx! { Badge { label: format!("{} active", active_runs.len()), tone: if active_runs.is_empty() { StatusTone::None } else { StatusTone::Warn } } },
            }
            section { class: "set",
                h3 { "Active builds" span { class: "note", "{active_runs.len()} running or queued" } }
                div {
                    if active_runs.is_empty() {
                        div { class: "empty", "Nothing building right now." }
                    } else {
                        table {
                            thead { tr { th { "repository" } th { "build" } th { "status" } th { "for" } th { "started" } if is_admin { th { "" } } } }
                            tbody {
                                for run in active_runs {
                                    {
                                        let rid = run.id.clone();
                                        let rrepo = run.repo.clone();
                                        let rid_cancel = run.id.clone();
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        rsx! {
                                            tr {
                                                td { b { "{run.repo}" } }
                                                td {
                                                    a {
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let client = c1.clone();
                                                            let id = rid.clone();
                                                            route.set(RepoRoute::Build(rrepo.clone(), id.clone()));
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                st.load_run(&client, id).await;
                                                                store.set(st);
                                                            });
                                                        },
                                                        "{run_label(run.number, &run.id)}"
                                                    }
                                                }
                                                td { Badge { label: run.status.clone(), tone: status_tone(&run.status) } }
                                                td { "{run.branch}" }
                                                td { class: "mute", "{fmt_when(&run.created_at)}" }
                                                if is_admin {
                                                    td { class: "num",
                                                        ConfirmButton {
                                                            label: "Stop".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c2.clone();
                                                                let id = rid_cancel.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.cancel_run(&client, &id).await {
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
        };
    }

    // Default tab: Repositories (Home -> Owner -> Repo -> Build)
    let ov_opt = current.overview.data();
    let Some(ov) = ov_opt else {
        return rsx! {
            PageBand { title: "Repositories".to_owned(), icon: "overview".to_owned() }
            match &current.overview {
                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                _ => rsx! { div { class: "card mute", "Loading repositories…" } },
            }
        };
    };

    // Group runs by repo full_name / repo_id
    let mut runs_by_repo: BTreeMap<String, Vec<&RunSummary>> = BTreeMap::new();
    for r in &ov.runs {
        if !r.repo.is_empty() {
            runs_by_repo.entry(r.repo.clone()).or_default().push(r);
        }
        if !r.repo_id.is_empty() && r.repo_id != r.repo {
            runs_by_repo.entry(r.repo_id.clone()).or_default().push(r);
        }
    }
    let repo_runs = |repo: &RepoSummary| -> Vec<&RunSummary> {
        let mut list = runs_by_repo
            .get(&repo.full_name)
            .or_else(|| runs_by_repo.get(&repo.id))
            .cloned()
            .unwrap_or_default();
        list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        list
    };
    let repo_tone = |repo: &RepoSummary| -> StatusTone {
        if !repo.enabled {
            return StatusTone::None;
        }
        repo_runs(repo)
            .first()
            .map(|r| status_tone(&r.status))
            .unwrap_or(StatusTone::None)
    };

    match route() {
        RepoRoute::Build(repo_full, _run_id) => {
            let owner = repo_full.split('/').next().unwrap_or("").to_owned();
            let rname = repo_full
                .rsplit('/')
                .next()
                .unwrap_or(&repo_full)
                .to_owned();
            let o_crumb = owner.clone();
            let rf_crumb = repo_full.clone();
            rsx! {
                if let LoadState::Ready(detail) = &current.active_run {
                    {
                        let r_label = run_label(detail.run.number, &detail.run.id);
                        let rid_restart = detail.run.id.clone();
                        let rid_cancel = detail.run.id.clone();
                        let c1 = transport.clone();
                        let c2 = transport.clone();
                        rsx! {
                            PageBand {
                                title: format!("Build {r_label}"),
                                icon: "builds".to_owned(),
                                crumbs: vec![
                                    ("home".to_owned(), "Repositories".to_owned()),
                                    (format!("owner:{o_crumb}"), owner.clone()),
                                    (format!("repo:{rf_crumb}"), rname.clone()),
                                ],
                                on_crumb: move |tgt: String| {
                                    if tgt == "home" {
                                        route.set(RepoRoute::Home);
                                    } else if let Some(o) = tgt.strip_prefix("owner:") {
                                        route.set(RepoRoute::Owner(o.to_owned()));
                                    } else if let Some(r) = tgt.strip_prefix("repo:") {
                                        route.set(RepoRoute::Repo(r.to_owned()));
                                    }
                                },
                                summary: rsx! {
                                    Badge { label: detail.run.status.clone(), tone: status_tone(&detail.run.status) }
                                    span { "{detail.run.branch}" }
                                    code { "{detail.run.commit}" }
                                    span { "started {fmt_when(&detail.run.created_at)}" }
                                },
                            }
                            if is_admin {
                                div { class: "actions", style: "margin-bottom: 16px;",
                                    button {
                                        r#type: "button",
                                        class: "small",
                                        onclick: move |_| {
                                            let client = c1.clone();
                                            let id = rid_restart.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.restart_run(&client, &id).await {
                                                    Ok(res) => {
                                                        store.set(st);
                                                        on_flash.call(Flash::success(res.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        },
                                        "Restart"
                                    }
                                    ConfirmButton {
                                        label: "Cancel".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c2.clone();
                                            let id = rid_cancel.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.cancel_run(&client, &id).await {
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
                            if let Some(err) = &detail.run.error {
                                section { class: "set danger",
                                    h3 { StatusDot { tone: StatusTone::Fail } "error" }
                                    div { pre { "{err}" } }
                                }
                            }
                            section { class: "set",
                                h3 {
                                    "Attributes"
                                    span { class: "note", "{detail.jobs.len()} attributes" }
                                }
                                div {
                                    if detail.jobs.is_empty() {
                                        div { class: "empty", "nothing evaluated yet" }
                                    } else {
                                        table {
                                            thead { tr { th { "attribute" } th { "system" } th { "status" } th { "took" } th { "publications" } th { "" } } }
                                            tbody {
                                                for job in &detail.jobs {
                                                    {
                                                        let jid = job.id.clone();
                                                        let stream_slot = log_stream.clone();
                                                        let jtone = status_tone(&job.status);
                                                        let took = format_duration_between(job.started_at.as_deref(), job.finished_at.as_deref());
                                                        rsx! {
                                                            tr {
                                                                td {
                                                                    StatusDot { tone: jtone }
                                                                    code { "{job.attr}" }
                                                                    if let Some(jerr) = &job.error {
                                                                        div { class: "mute attr-error", "{jerr}" }
                                                                    }
                                                                }
                                                                td { class: "nowrap", "{job.system}" }
                                                                td {
                                                                    Badge { label: job.status.clone(), tone: jtone }
                                                                    if job.cached { span { class: "mute", " cached" } }
                                                                    if let Some(pin) = &job.pin { span { class: "mute", " pin {pin}" } }
                                                                }
                                                                td { class: "mute nowrap", "{took}" }
                                                                td {
                                                                    for pub_item in &job.publications {
                                                                        {
                                                                            let pid = pub_item.id.clone();
                                                                            let c = transport.clone();
                                                                            rsx! {
                                                                                span { class: "actions",
                                                                                    Badge { label: format!("{}: {}", pub_item.target_cache, pub_item.status), tone: status_tone(&pub_item.status) }
                                                                                    if is_admin && pub_item.status == "failed" {
                                                                                        button {
                                                                                            r#type: "button",
                                                                                            class: "ghost small",
                                                                                            onclick: move |_| {
                                                                                                let client = c.clone();
                                                                                                let id = pid.clone();
                                                                                                spawn(async move {
                                                                                                    let mut st = store.read().clone();
                                                                                                    match st.retry_publication(&client, &id).await {
                                                                                                        Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                                    }
                                                                                                });
                                                                                            },
                                                                                            "Retry"
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                td { class: "num",
                                                                    a {
                                                                        href: "#",
                                                                        onclick: move |e| {
                                                                            e.prevent_default();
                                                                            open_log_stream(store, &stream_slot, jid.clone());
                                                                        },
                                                                        "log"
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
                            if current.active_log_job.is_some() {
                                section { class: "set",
                                    h3 {
                                        "Build log"
                                        span { class: "note",
                                            if current.log_streaming { "streaming" } else { "complete" }
                                        }
                                    }
                                    div {
                                        pre { class: "log", "{current.log_buffer}" }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    PageBand {
                        title: "Build".to_owned(),
                        icon: "builds".to_owned(),
                        crumbs: vec![("home".to_owned(), "Repositories".to_owned())],
                        on_crumb: move |_| route.set(RepoRoute::Home),
                    }
                    div { class: "card mute", "Loading build details…" }
                }
            }
        }
        RepoRoute::Repo(repo_full) => {
            if let Some(repo) = ov.repos.iter().find(|r| r.full_name == repo_full) {
                let runs = repo_runs(repo);
                let latest = runs.first().copied();
                let passed = runs
                    .iter()
                    .take(20)
                    .filter(|r| status_tone(&r.status) == StatusTone::Ok)
                    .count();
                let broken = runs
                    .iter()
                    .take(20)
                    .filter(|r| status_tone(&r.status) == StatusTone::Fail)
                    .count();
                let other = runs.len().min(20).saturating_sub(passed + broken);
                let owner_c = repo.owner.clone();
                let full_trig = repo.full_name.clone();
                let c_trig = transport.clone();

                rsx! {
                    PageBand {
                        title: repo.name.clone(),
                        icon: "repo".to_owned(),
                        crumbs: vec![
                            ("home".to_owned(), "Repositories".to_owned()),
                            (format!("owner:{owner_c}"), repo.owner.clone()),
                        ],
                        on_crumb: move |tgt: String| {
                            if tgt == "home" {
                                route.set(RepoRoute::Home);
                            } else if let Some(o) = tgt.strip_prefix("owner:") {
                                route.set(RepoRoute::Owner(o.to_owned()));
                            }
                        },
                        summary: rsx! {
                            if let Some(l) = latest {
                                Badge { label: l.status.clone(), tone: status_tone(&l.status) }
                            }
                            if !repo.enabled { Badge { label: "off", tone: StatusTone::None } }
                            if repo.private { Badge { label: "private", tone: StatusTone::None } }
                            if !repo.url.is_empty() { code { "{repo.url}" } }
                        },
                    }
                    if is_admin && repo.enabled {
                        div { class: "actions", style: "margin-bottom: 16px;",
                            button {
                                r#type: "button",
                                class: "small",
                                onclick: move |_| {
                                    let client = c_trig.clone();
                                    let req = TriggerRunReq { repo: full_trig.clone(), branch: None, commit: None };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.trigger_run(&client, req).await {
                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Build now"
                            }
                        }
                    }
                    div { class: "grid",
                        if let Some(l) = latest {
                            {
                                let ltone = status_tone(&l.status);
                                let lcls = format!("tile {}", ltone.css_class());
                                let lid = l.id.clone();
                                let lrepo = repo.full_name.clone();
                                let c_open = transport.clone();
                                rsx! {
                                    div { class: "{lcls}",
                                        h3 { StatusDot { tone: ltone } "Latest build" }
                                        dl {
                                            dt { "build" }
                                            dd {
                                                a {
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = c_open.clone();
                                                        let id = lid.clone();
                                                        route.set(RepoRoute::Build(lrepo.clone(), id.clone()));
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_run(&client, id).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{run_label(l.number, &l.id)}"
                                                }
                                                " "
                                                Badge { label: l.status.clone(), tone: ltone }
                                            }
                                            dt { "branch" }
                                            dd { "{l.branch}" }
                                            dt { "started" }
                                            dd { "{fmt_when(&l.created_at)}" }
                                        }
                                    }
                                }
                            }
                            div { class: "tile",
                                h3 {
                                    StatusDot { tone: if broken > 0 { StatusTone::Warn } else { StatusTone::Ok } }
                                    "Last {plural(runs.len().min(20), \"build\", \"builds\")}"
                                }
                                dl {
                                    dt { "passed" } dd { "{passed}" }
                                    dt { "failed" } dd { "{broken}" }
                                    dt { "other" } dd { "{other}" }
                                }
                            }
                        }
                        div { class: "tile",
                            h3 { "Repository" }
                            dl {
                                dt { "branch" } dd { code { "{repo.default_branch}" } }
                                dt { "checks" } dd { "every {repo.poll_interval}s" }
                            }
                        }
                    }
                    section { class: "set",
                        h3 {
                            "Builds"
                            span { class: "note", "{plural(runs.len(), \"build\", \"builds\")}" }
                        }
                        div {
                            if runs.is_empty() {
                                div { class: "empty", "no builds yet: push a commit" }
                            } else {
                                table {
                                    thead { tr { th { "build" } th { "status" } th { "for" } th { "commit" } th { "started" } th { "took" } } }
                                    tbody {
                                        for b in runs {
                                            {
                                                let bid = b.id.clone();
                                                let brepo = repo.full_name.clone();
                                                let c_b = transport.clone();
                                                let short_sha = &b.commit[..b.commit.len().min(10)];
                                                let took = format_duration_between(
                                                    b.started_at.as_deref().or(Some(b.created_at.as_str())),
                                                    b.finished_at.as_deref(),
                                                );
                                                rsx! {
                                                    tr {
                                                        td {
                                                            a {
                                                                href: "#",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    let client = c_b.clone();
                                                                    let id = bid.clone();
                                                                    route.set(RepoRoute::Build(brepo.clone(), id.clone()));
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        st.load_run(&client, id).await;
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "{run_label(b.number, &b.id)}"
                                                            }
                                                        }
                                                        td { Badge { label: b.status.clone(), tone: status_tone(&b.status) } }
                                                        td { "{b.branch}" }
                                                        td { code { "{short_sha}" } }
                                                        td { class: "mute nowrap", "{fmt_when(&b.created_at)}" }
                                                        td { class: "mute nowrap", "{took}" }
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
            } else {
                rsx! {
                    PageBand {
                        title: "Repositories".to_owned(),
                        icon: "overview".to_owned(),
                    }
                    div { class: "card empty", "Repository not found." }
                }
            }
        }
        RepoRoute::Owner(owner_name) => {
            let group: Vec<&RepoSummary> =
                ov.repos.iter().filter(|r| r.owner == owner_name).collect();
            let mut fail_c = 0usize;
            let mut warn_c = 0usize;
            let mut ok_c = 0usize;
            let mut idle_c = 0usize;
            for r in &group {
                match repo_tone(r) {
                    StatusTone::Fail => fail_c += 1,
                    StatusTone::Warn => warn_c += 1,
                    StatusTone::Ok => ok_c += 1,
                    StatusTone::None => idle_c += 1,
                }
            }
            rsx! {
                PageBand {
                    title: owner_name.clone(),
                    icon: "org".to_owned(),
                    crumbs: vec![("home".to_owned(), "Repositories".to_owned())],
                    on_crumb: move |_| route.set(RepoRoute::Home),
                    summary: rsx! {
                        Badge { label: plural(group.len(), "repository", "repositories"), tone: StatusTone::None }
                        if fail_c > 0 { Badge { label: format!("{fail_c} failed"), tone: StatusTone::Fail } }
                        if warn_c > 0 { Badge { label: format!("{warn_c} building"), tone: StatusTone::Warn } }
                        if ok_c > 0 { Badge { label: format!("{ok_c} ok"), tone: StatusTone::Ok } }
                        if idle_c > 0 { Badge { label: format!("{idle_c} idle"), tone: StatusTone::None } }
                    },
                }
                div { class: "grid",
                    for r in group {
                        {
                            let runs = repo_runs(r);
                            let latest = runs.first().copied();
                            let tone = repo_tone(r);
                            let rfull = r.full_name.clone();
                            rsx! {
                                a {
                                    class: "tile",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        route.set(RepoRoute::Repo(rfull.clone()));
                                    },
                                    h3 {
                                        StatusDot { tone }
                                        "{r.name}"
                                        if r.private { Badge { label: "private", tone: StatusTone::None } }
                                        if !r.enabled { Badge { label: "off", tone: StatusTone::None } }
                                    }
                                    dl {
                                        if let Some(l) = latest {
                                            dt { "latest" }
                                            dd {
                                                Badge { label: l.status.clone(), tone: status_tone(&l.status) }
                                                " "
                                                span { class: "mute", "{run_label(l.number, &l.id)}" }
                                            }
                                            dt { "branch" } dd { "{l.branch}" }
                                            dt { "started" } dd { "{fmt_when(&l.created_at)}" }
                                        } else {
                                            dt { "latest" } dd { span { class: "mute", if r.enabled { "no builds yet" } else { "off: no builds" } } }
                                            dt { "branch" } dd { "{r.default_branch}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        RepoRoute::Home => {
            // Group repos by owner (exact renderReposPage)
            let mut by_owner: BTreeMap<String, Vec<&RepoSummary>> = BTreeMap::new();
            for r in &ov.repos {
                let owner_key = if r.owner.is_empty() {
                    r.full_name.split('/').next().unwrap_or("repos").to_owned()
                } else {
                    r.owner.clone()
                };
                by_owner.entry(owner_key).or_default().push(r);
            }
            let mut fail_c = 0usize;
            let mut warn_c = 0usize;
            let mut ok_c = 0usize;
            let mut idle_c = 0usize;
            for r in &ov.repos {
                match repo_tone(r) {
                    StatusTone::Fail => fail_c += 1,
                    StatusTone::Warn => warn_c += 1,
                    StatusTone::Ok => ok_c += 1,
                    StatusTone::None => idle_c += 1,
                }
            }
            let mut recent: Vec<&RunSummary> = ov.runs.iter().collect();
            recent.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            recent.truncate(12);

            rsx! {
                PageBand {
                    title: "Repositories".to_owned(),
                    icon: "overview".to_owned(),
                    summary: rsx! {
                        Badge { label: plural(by_owner.len(), "owner", "owners"), tone: StatusTone::None }
                        Badge { label: plural(ov.repos.len(), "repository", "repositories"), tone: StatusTone::None }
                        if fail_c > 0 { Badge { label: format!("{fail_c} failed"), tone: StatusTone::Fail } }
                        if warn_c > 0 { Badge { label: format!("{warn_c} building"), tone: StatusTone::Warn } }
                        if ok_c > 0 { Badge { label: format!("{ok_c} ok"), tone: StatusTone::Ok } }
                        if idle_c > 0 { Badge { label: format!("{idle_c} idle"), tone: StatusTone::None } }
                    },
                }
                if is_admin {
                    details { class: "reveal",
                        summary {
                            Icon { name: "plus".to_owned(), size: 15 }
                            "Trigger build"
                        }
                        div { class: "panel",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "repository" }
                                    input { placeholder: "org/repo", value: "{trig_repo}", oninput: move |e| trig_repo.set(e.value()) }
                                    label { "branch" }
                                    input { placeholder: "main (optional)", value: "{trig_branch}", oninput: move |e| trig_branch.set(e.value()) }
                                }
                                div { class: "actions",
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let branch = Some(trig_branch()).filter(|s| !s.trim().is_empty());
                                                    let req = TriggerRunReq { repo: trig_repo(), branch, commit: None };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.trigger_run(&client, req).await {
                                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Build now"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if by_owner.is_empty() {
                    div { class: "card empty", "no repositories yet" }
                } else {
                    div { class: "grid",
                        for (owner, group) in by_owner {
                            {
                                let off = group.iter().filter(|r| !r.enabled).count();
                                let newest = group
                                    .iter()
                                    .filter_map(|r| repo_runs(r).first().map(|run| run.created_at.as_str()))
                                    .max();
                                let mut gf = 0usize;
                                let mut gw = 0usize;
                                let mut go = 0usize;
                                let mut gi = 0usize;
                                for r in &group {
                                    match repo_tone(r) {
                                        StatusTone::Fail => gf += 1,
                                        StatusTone::Warn => gw += 1,
                                        StatusTone::Ok => go += 1,
                                        StatusTone::None => gi += 1,
                                    }
                                }
                                let state = worst_tone(group.iter().map(|r| repo_tone(r)));
                                let owner_click = owner.clone();
                                rsx! {
                                    a {
                                        class: "tile",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            route.set(RepoRoute::Owner(owner_click.clone()));
                                        },
                                        h3 {
                                            StatusDot { tone: state }
                                            "{owner}"
                                        }
                                        dl {
                                            dt { "repositories" }
                                            dd {
                                                "{group.len()}"
                                                if off > 0 { span { class: "mute", " · {off} off" } }
                                            }
                                            dt { "latest build" }
                                            dd {
                                                if let Some(ts) = newest {
                                                    "{fmt_when(ts)}"
                                                } else {
                                                    span { class: "mute", "none yet" }
                                                }
                                            }
                                        }
                                        div { class: "foot",
                                            if gf > 0 { Badge { label: format!("{gf} failed"), tone: StatusTone::Fail } }
                                            if gw > 0 { Badge { label: format!("{gw} building"), tone: StatusTone::Warn } }
                                            if go > 0 { Badge { label: format!("{go} ok"), tone: StatusTone::Ok } }
                                            if gi > 0 { Badge { label: format!("{gi} idle"), tone: StatusTone::None } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !recent.is_empty() {
                    section { class: "set",
                        h3 {
                            "Recent builds"
                            span { class: "note", "across every repository" }
                        }
                        div {
                            table {
                                thead { tr { th { "repository" } th { "build" } th { "status" } th { "for" } th { "started" } th { "took" } } }
                                tbody {
                                    for b in recent {
                                        {
                                            let rfull = b.repo.clone();
                                            let rfull2 = b.repo.clone();
                                            let bid = b.id.clone();
                                            let c_open = transport.clone();
                                            let took = format_duration_between(
                                                b.started_at.as_deref().or(Some(b.created_at.as_str())),
                                                b.finished_at.as_deref(),
                                            );
                                            rsx! {
                                                tr {
                                                    td {
                                                        a {
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                route.set(RepoRoute::Repo(rfull.clone()));
                                                            },
                                                            "{b.repo}"
                                                        }
                                                    }
                                                    td {
                                                        a {
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                let client = c_open.clone();
                                                                let id = bid.clone();
                                                                route.set(RepoRoute::Build(rfull2.clone(), id.clone()));
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    st.load_run(&client, id).await;
                                                                    store.set(st);
                                                                });
                                                            },
                                                            "{run_label(b.number, &b.id)}"
                                                        }
                                                    }
                                                    td { Badge { label: b.status.clone(), tone: status_tone(&b.status) } }
                                                    td { "{b.branch}" }
                                                    td { class: "mute nowrap", "{fmt_when(&b.created_at)}" }
                                                    td { class: "mute nowrap", "{took}" }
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

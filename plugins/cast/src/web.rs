//! Dioxus web plugin for `cast` (CI runs, live SSE log streaming, builders & secrets).

use crate::protocol::{LogStreamEvent, PutSecretReq, TriggerRunReq};
use crate::state::{CastStore, LoadState};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, SshKeysPanel, StatusDot},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, StatusTone, routes::encode_segment};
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

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        rsx! {
            CastView {
                transport: host.transport,
                active_tab: host.active_tab,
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
    if stamp.len() >= 16 {
        stamp[..16].replace('T', " ")
    } else if !stamp.is_empty() {
        stamp.to_owned()
    } else {
        "—".to_owned()
    }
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

#[component]
pub fn CastView(
    transport: BrowserTransport,
    active_tab: String,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(CastStore::default);
    let log_stream = use_hook(|| Rc::new(RefCell::new(None::<ActiveLogStream>)));
    let log_stream_drop = log_stream.clone();
    use_drop(move || {
        log_stream_drop.borrow_mut().take();
    });
    let mut loaded = use_signal(|| false);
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
            if let Some(bstate) = current.builders.data() {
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
                                            span { StatusDot { tone } "{b.name}" }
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
            }
        };
    }

    if active_tab == "secrets" {
        let s_count = current.secrets.data().map(|s| s.len()).unwrap_or(0);
        return rsx! {
            PageBand {
                title: "Settings & Secrets".to_owned(),
                icon: "key".to_owned(),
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

    if active_tab == "repos" {
        let ov_opt = current.overview.data();
        let repo_count = ov_opt.map(|o| o.repos.len()).unwrap_or(0);
        return rsx! {
            PageBand {
                title: "Repositories".to_owned(),
                icon: "repo".to_owned(),
                summary: rsx! { Badge { label: format!("{repo_count} repositories"), tone: StatusTone::None } },
            }
            if let Some(ov) = ov_opt {
                if ov.repos.is_empty() {
                    div { class: "card empty", "No repositories registered yet." }
                } else {
                    div { class: "grid",
                        for r in &ov.repos {
                            {
                                let latest = ov.runs.iter().find(|run| run.repo == r.full_name || run.repo_id == r.id);
                                let tone = match latest {
                                    Some(b) if r.enabled => status_tone(&b.status),
                                    _ => StatusTone::None,
                                };
                                let cls = format!("tile {}", tone.css_class());
                                rsx! {
                                    div { class: "{cls}",
                                        h3 {
                                            span { StatusDot { tone } "{r.full_name}" }
                                            Badge { label: if r.enabled { "enabled" } else { "off" }, tone }
                                        }
                                        dl {
                                            dt { "latest" }
                                            dd {
                                                if let Some(b) = latest {
                                                    Badge { label: b.status.clone(), tone: status_tone(&b.status) }
                                                    " "
                                                    span { class: "mute", "{run_label(b.number, &b.id)}" }
                                                } else {
                                                    span { class: "mute", "no builds yet" }
                                                }
                                            }
                                            dt { "branch" }
                                            dd { code { "{r.default_branch}" } }
                                            if let Some(b) = latest {
                                                dt { "started" }
                                                dd { "{fmt_when(&b.created_at)}" }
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

    // Default tab: Runs (recent builds + detail inspector + live SSE logs)
    let ov_opt = current.overview.data();
    let total_runs = ov_opt.map(|o| o.runs.len()).unwrap_or(0);
    let failed_runs = ov_opt
        .map(|o| {
            o.runs
                .iter()
                .filter(|r| status_tone(&r.status) == StatusTone::Fail)
                .count()
        })
        .unwrap_or(0);
    let active_runs = ov_opt
        .map(|o| {
            o.runs
                .iter()
                .filter(|r| status_tone(&r.status) == StatusTone::Warn)
                .count()
        })
        .unwrap_or(0);
    let ok_runs = ov_opt
        .map(|o| {
            o.runs
                .iter()
                .filter(|r| status_tone(&r.status) == StatusTone::Ok)
                .count()
        })
        .unwrap_or(0);

    rsx! {
        PageBand {
            title: "Builds".to_owned(),
            icon: "builds".to_owned(),
            summary: rsx! {
                Badge { label: format!("{total_runs} runs"), tone: StatusTone::None }
                if failed_runs > 0 { Badge { label: format!("{failed_runs} failed"), tone: StatusTone::Fail } }
                if active_runs > 0 { Badge { label: format!("{active_runs} building"), tone: StatusTone::Warn } }
                if ok_runs > 0 { Badge { label: format!("{ok_runs} ok"), tone: StatusTone::Ok } }
            },
        }
        div { class: "tb",
            div { class: "joined",
                input {
                    placeholder: "Filter repo…",
                    value: "{current.repo_filter}",
                    oninput: move |e| store.write().repo_filter = e.value(),
                }
                select {
                    value: "{current.status_filter}",
                    onchange: move |e| store.write().status_filter = e.value(),
                    option { value: "all", "all statuses" }
                    option { value: "running", "running" }
                    option { value: "succeeded", "succeeded" }
                    option { value: "failed", "failed" }
                }
            }
            details { class: "reveal",
                summary {
                    Icon { name: "plus".to_owned(), size: 15 }
                    "Trigger build"
                }
                div { class: "panel",
                    div { class: "stack",
                        div { class: "fields",
                            label { "repository" }
                            input { placeholder: "org/team/repo", value: "{trig_repo}", oninput: move |e| trig_repo.set(e.value()) }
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

        section { class: "set",
            h3 {
                "Recent builds"
                span { class: "note", "across every repository" }
            }
            div {
                table {
                    thead { tr { th { "repository" } th { "build" } th { "status" } th { "for" } th { "commit" } th { "started" } th { "" } } }
                    tbody {
                        for run in current.filtered_runs() {
                            {
                                let rid = run.id.clone();
                                let rid_restart = run.id.clone();
                                let c1 = transport.clone();
                                let c2 = transport.clone();
                                let short_commit = &run.commit[..run.commit.len().min(10)];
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
                                        td { code { "{short_commit}" } }
                                        td { class: "mute", "{fmt_when(&run.created_at)}" }
                                        td { class: "num",
                                            span { class: "actions",
                                                button {
                                                    r#type: "button",
                                                    class: "ghost small",
                                                    onclick: move |_| {
                                                        let client = c2.clone();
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

        if let LoadState::Ready(detail) = &current.active_run {
            if let Some(err) = &detail.run.error {
                section { class: "set danger",
                    h3 { StatusDot { tone: StatusTone::Fail } "error" }
                    div { pre { "{err}" } }
                }
            }
            section { class: "set",
                h3 {
                    "Attributes · {detail.run.repo} {run_label(detail.run.number, &detail.run.id)}"
                    span { class: "note", "{detail.jobs.len()} attributes" }
                }
                div {
                    table {
                        thead { tr { th { "attribute" } th { "system" } th { "status" } th { "publications" } th { "" } } }
                        tbody {
                            for job in &detail.jobs {
                                {
                                    let jid = job.id.clone();
                                    let stream_slot = log_stream.clone();
                                    let jtone = status_tone(&job.status);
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
                                            td {
                                                for pub_item in &job.publications {
                                                    {
                                                        let pid = pub_item.id.clone();
                                                        let c = transport.clone();
                                                        rsx! {
                                                            span { class: "actions",
                                                                Badge { label: format!("{}: {}", pub_item.target_cache, pub_item.status), tone: status_tone(&pub_item.status) }
                                                                if pub_item.status == "failed" {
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
                                                button {
                                                    r#type: "button",
                                                    class: "ghost small",
                                                    onclick: move |_| open_log_stream(store, &stream_slot, jid.clone()),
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
            if current.active_log_job.is_some() {
                section { class: "set",
                    h3 {
                        "Build log"
                        span { class: "note",
                            if current.log_streaming {
                                Badge { label: "streaming", tone: StatusTone::Warn }
                            } else {
                                Badge { label: "complete", tone: StatusTone::Ok }
                            }
                        }
                    }
                    div {
                        pre { class: "log", "{current.log_buffer}" }
                    }
                }
            }
        }
    }
}

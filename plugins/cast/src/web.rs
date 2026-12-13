//! Dioxus web plugin for `cast` (CI runs, live SSE log streaming, builders & secrets).

use crate::protocol::{LogStreamEvent, PutSecretReq, TriggerRunReq};
use crate::state::{CastStore, LoadState};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, SshKeysPanel},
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
        "succeeded" | "cached" | "ready" | "ok" => StatusTone::Ok,
        "failed" | "error" => StatusTone::Fail,
        "queued" | "evaluating" | "building" | "running" | "publishing" => StatusTone::Warn,
        _ => StatusTone::None,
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

    rsx! {
        div { class: "pagehead",
            div {
                h1 { "cast" }
                div { class: "summary", "CI builds, live base64-decoded SSE logs, builders & job secrets" }
            }
        }

        if active_tab == "ssh" {
            SshKeysPanel { transport: transport.clone(), on_flash }
        } else if active_tab == "builders" {
            if let Some(bstate) = current.builders.data() {
                section { class: "set",
                    h3 { "Remote Builders ({bstate.builders.len()})" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "Name" } th { "Address" } th { "Systems" } th { "Jobs" } th { "Actions" } } }
                            tbody {
                                for b in &bstate.builders {
                                    {
                                        let bn_check = b.name.clone();
                                        let bn_key = b.name.clone();
                                        let c1 = transport.clone();
                                        let c2 = transport.clone();
                                        rsx! {
                                            tr {
                                                td { b { "{b.name}" } }
                                                td { code { "{b.user}@{b.address}" } }
                                                td { "{b.systems.join(\", \")}" }
                                                td { class: "num", "{b.jobs}" }
                                                td { class: "row",
                                                    button {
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
                                                        "Refresh Hostkey"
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
        } else if active_tab == "secrets" {
            section { class: "set",
                h3 { "Put Job Secret" }
                div { class: "body",
                    div { class: "fields",
                        label { "Name" }
                        input { placeholder: "SIGNING_KEY", value: "{sec_name}", oninput: move |e| sec_name.set(e.value()) }
                        label { "Repo (blank = global)" }
                        input { placeholder: "org/team/repo", value: "{sec_repo}", oninput: move |e| sec_repo.set(e.value()) }
                        label { "Value" }
                        input { r#type: "password", value: "{sec_val}", oninput: move |e| sec_val.set(e.value()) }
                    }
                    div { class: "tb", style: "margin-top: 10px;",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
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
                                    "Save Secret"
                                }
                            }
                        }
                    }
                    if let Some(secs) = current.secrets.data() {
                        table {
                            thead { tr { th { "Name" } th { "Scope" } th { "" } } }
                            tbody {
                                for s in secs {
                                    {
                                        let sname = s.name.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { code { "{s.name}" } }
                                                td { "{s.scope}" }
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
        } else if active_tab == "repos" {
            if let Some(ov) = current.overview.data() {
                section { class: "set",
                    h3 { "Repositories ({ov.repos.len()})" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "Repository" } th { "Default Branch" } th { "Enabled" } } }
                            tbody {
                                for r in &ov.repos {
                                    tr {
                                        td { b { "{r.full_name}" } }
                                        td { code { "{r.default_branch}" } }
                                        td { Badge { label: if r.enabled { "enabled" } else { "paused" }, tone: if r.enabled { StatusTone::Ok } else { StatusTone::None } } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            section { class: "set",
                h3 { "Trigger Build Run" }
                div { class: "body",
                    div { class: "tb",
                        input { placeholder: "org/team/repo", value: "{trig_repo}", oninput: move |e| trig_repo.set(e.value()) }
                        input { placeholder: "branch (optional)", value: "{trig_branch}", oninput: move |e| trig_branch.set(e.value()) }
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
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
                                    "Trigger Run"
                                }
                            }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Recent Runs" }
                div { class: "body scroll",
                    div { class: "tb",
                        input {
                            placeholder: "Filter repo...",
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
                    table {
                        thead { tr { th { "Run" } th { "Repo" } th { "Branch" } th { "Status" } th { "Actions" } } }
                        tbody {
                            for run in current.filtered_runs() {
                                {
                                    let rid = run.id.clone();
                                    let rid_restart = run.id.clone();
                                    let c1 = transport.clone();
                                    let c2 = transport.clone();
                                    rsx! {
                                        tr {
                                            td {
                                                button {
                                                    class: "ghost small",
                                                    onclick: move |_| {
                                                        let client = c1.clone();
                                                        let id = rid.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_run(&client, id).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    code { "{run.id}" }
                                                }
                                            }
                                            td { "{run.repo}" }
                                            td { code { "{run.branch}" } }
                                            td { Badge { label: run.status.clone(), tone: status_tone(&run.status) } }
                                            td {
                                                button {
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

            if let LoadState::Ready(detail) = &current.active_run {
                section { class: "set",
                    h3 { "Run {detail.run.id} · Jobs ({detail.jobs.len()})" }
                    div { class: "body scroll",
                        table {
                            thead { tr { th { "Attr" } th { "System" } th { "Status" } th { "Publications" } th { "Log" } } }
                            tbody {
                                for job in &detail.jobs {
                                    {
                                        let jid = job.id.clone();
                                        let stream_slot = log_stream.clone();
                                        rsx! {
                                            tr {
                                                td { code { "{job.attr}" } }
                                                td { "{job.system}" }
                                                td { Badge { label: job.status.clone(), tone: status_tone(&job.status) } }
                                                td {
                                                    for pub_item in &job.publications {
                                                        {
                                                            let pid = pub_item.id.clone();
                                                            let c = transport.clone();
                                                            rsx! {
                                                                span { class: "row",
                                                                    Badge { label: format!("{}: {}", pub_item.target_cache, pub_item.status), tone: status_tone(&pub_item.status) }
                                                                    if pub_item.status == "failed" {
                                                                        button {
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
                                                td {
                                                    button {
                                                        class: "ghost small",
                                                        onclick: move |_| open_log_stream(store, &stream_slot, jid.clone()),
                                                        "Stream Log"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if current.active_log_job.is_some() {
                            h2 {
                                "Live Log "
                                if current.log_streaming {
                                    Badge { label: "streaming", tone: StatusTone::Warn }
                                } else {
                                    Badge { label: "complete", tone: StatusTone::Ok }
                                }
                            }
                            pre { class: "logview", "{current.log_buffer}" }
                        }
                    }
                }
            }
        }
    }
}

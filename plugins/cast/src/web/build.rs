//! Build Detail view (waterfall Gantt, manifests, attempts & observations, NAR downloads) and Interactive Build Log view.

use crate::ansi::{LogBlock, LogLine, parse_ansi_spans, parse_log_blocks, strip_ansi_plain};
use crate::protocol::{
    JobDetail, LogSearchResponse, ProvenanceList, ProvenanceVerifyReq, ProvenanceVerifyResult,
    RestartRunReq, RunCompareResult, is_active_status,
};
use crate::state::{CastStore, LoadState};
use crate::web::{
    LogStreamSlot, RepoRoute, RepoTab, close_log_stream, download_text_file, fmt_secs_compact,
    fmt_took, fmt_when, now_secs, open_log_stream, repo_band_tabs, run_label, run_target,
    run_version_tag, short_error, status_tone,
};
use dioxus::prelude::*;
use halo_core::format::{format_bytes, parse_iso_to_epoch};
use halo_plugin::{
    kit::{
        Badge, ConfirmButton, CopyButton, Icon, LiveStatusPill, PageBand, StatusDot,
        copy_with_feedback,
    },
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone, routes::encode_segment};
use std::collections::BTreeSet;

fn job_sort_rank(status: &str) -> u8 {
    match status_tone(status) {
        StatusTone::Fail => 0,
        StatusTone::Warn => 1,
        StatusTone::None => 2,
        StatusTone::Ok => 3,
    }
}

fn line_matches(plain: &str, query: &str, use_regex: bool) -> bool {
    if query.is_empty() {
        return false;
    }
    if use_regex {
        let re = web_sys::js_sys::RegExp::new(query, "i");
        re.test(plain)
    } else {
        plain
            .to_ascii_lowercase()
            .contains(&query.to_ascii_lowercase())
    }
}

fn is_valid_regex(pattern: &str) -> bool {
    if pattern.is_empty() {
        return true;
    }
    // Check via Function/try-catch is not needed if we catch invalid syntax cleanly:
    // Use js_sys::Function to safely validate RegExp construction without panicking in WASM.
    let f = web_sys::js_sys::Function::new_with_args(
        "p",
        "try { new RegExp(p, 'i'); return true; } catch (e) { return false; }",
    );
    f.call1(
        &wasm_bindgen::JsValue::NULL,
        &wasm_bindgen::JsValue::from_str(pattern),
    )
    .ok()
    .and_then(|v| v.as_bool())
    .unwrap_or(false)
}

fn scroll_to_log_line(line_no: usize) {
    if let Some(doc) = web_sys::window().and_then(|w| w.document())
        && let Some(el) = doc.get_element_by_id(&format!("log-line-{line_no}"))
    {
        el.scroll_into_view();
    }
}

fn timeline_bar(offset: i64, duration: i64, span: f64) -> (f64, f64) {
    let left = (offset as f64 / span * 100.0).min(98.8);
    let width = (duration.max(1) as f64 / span * 100.0)
        .max(1.2)
        .min(100.0 - left);
    (left, width)
}

#[component]
fn BuildWaterfall(jobs: Vec<JobDetail>, on_select_job: EventHandler<JobDetail>) -> Element {
    let now = now_secs();

    struct WfItem {
        job: JobDetail,
        start: i64,
        end: i64,
    }

    let mut items: Vec<WfItem> = jobs
        .into_iter()
        .filter_map(|j| {
            let s = j.started_at.as_deref().and_then(parse_iso_to_epoch)?;
            let e = j
                .finished_at
                .as_deref()
                .and_then(parse_iso_to_epoch)
                .unwrap_or_else(|| if is_active_status(&j.status) { now } else { s });
            Some(WfItem {
                job: j,
                start: s,
                end: e.max(s),
            })
        })
        .collect();

    if items.is_empty() {
        return rsx! {};
    }

    items.sort_by(|a, b| {
        a.job
            .system
            .cmp(&b.job.system)
            .then_with(|| a.start.cmp(&b.start))
            .then_with(|| a.job.attr.cmp(&b.job.attr))
    });

    let min_start = items.iter().map(|i| i.start).min().unwrap_or(0);
    let max_end = items.iter().map(|i| i.end).max().unwrap_or(min_start + 1);
    let total_span = (max_end - min_start).max(1) as f64;
    let total_disp = fmt_secs_compact((max_end - min_start).max(0));

    rsx! {
        section { class: "set",
            h3 {
                "Timeline"
                span { class: "note", "{items.len()} jobs · span {total_disp}" }

            }
            div { class: "wf-list",
                for item in items {
                    {
                        let dur = (item.end - item.start).max(0);
                        let (left_pct,width_pct)=timeline_bar(item.start-min_start,dur,total_span);
                        let tone = status_tone(&item.job.status);
                        let bar_cls = format!("wf-bar {}", tone.css_class());
                        let dur_disp = fmt_secs_compact(dur);
                        let bname = item.job.builder.as_deref().unwrap_or("—");
                        let tip = format!(
                            "{} ({}) · {} · builder: {} · {}",
                            item.job.attr, item.job.system, item.job.status, bname, dur_disp
                        );
                        let platform=format!("{}.",item.job.system);
                        let attr=item.job.attr.replacen(&platform,"",1);
                        let j_click = item.job.clone();
                        rsx! {
                            div {
                                class: "wf-row",
                                title: "{tip}",
                                role:"button",tabindex:0,aria_label:"Open log for {tip}",
                                onkeydown:{let job=j_click.clone();move|e:KeyboardEvent|{
                                    if e.key()==Key::Enter || e.key()==Key::Character(" ".into()){e.prevent_default();on_select_job.call(job.clone());}
                                }},
                                onclick: move |_| on_select_job.call(j_click.clone()),
                                div { class: "wf-label",
                                    span { class: "chip", "{item.job.system}" }
                                    code { "{attr}" }
                                }
                                div { class: "wf-track",
                                    div {
                                        class: "{bar_cls}",
                                        style: "left: {left_pct:.2}%; width: {width_pct:.2}%;",
                                    }
                                }
                                div { class: "wf-meta mute",
                                    span { "{dur_disp}" }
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
pub fn BuildDetailView(
    mut store: Signal<CastStore>,
    forge: String,
    owner: String,
    name: String,
    run_id: String,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    mut live_enabled: Signal<bool>,
    live_clock: Signal<u64>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let _tick = live_clock();
    let mut selected_attempts_job = use_signal(|| Option::<(String, String)>::None);
    let mut attempts = use_signal(|| LoadState::Idle);
    let mut selected_prov_job = use_signal(|| Option::<(String, String)>::None);
    let mut provenance_state = use_signal(|| LoadState::<ProvenanceList>::Idle);
    let mut prov_verify_state = use_signal(|| Option::<ProvenanceVerifyResult>::None);
    let mut compare_open = use_signal(|| false);
    let mut compare_state = use_signal(|| LoadState::<RunCompareResult>::Idle);
    let mut manifest_opened = use_signal(|| false);
    let mut job_filter = use_signal(String::new);
    let load_id = run_id.clone();
    let load_client = transport.clone();
    use_future(move || {
        let id = load_id.clone();
        let client = load_client.clone();
        async move {
            let mut st = CastStore::default();
            st.load_run(&client, id).await;
            let mut current = store.write();
            current.active_run = st.active_run;
            current.active_manifests = LoadState::Idle;
        }
    });

    let current = store.read().clone();
    let tabs = repo_band_tabs(is_admin, RepoTab::Builds, None, false);

    let f_c = forge.clone();
    let o_c = owner.clone();
    let n_c = name.clone();
    let f_t = forge.clone();
    let o_t = owner.clone();
    let n_t = name.clone();

    let Some(detail) = current.active_run.data().filter(|d| d.run.id == run_id) else {
        return rsx! {
            PageBand {
                title: "Build".to_owned(),
                icon: "builds".to_owned(),
                crumbs: {
                    let mut crumbs = super::folder_crumbs(&owner);
                    crumbs.push(("repo".to_owned(), name.clone()));

                    crumbs
                },
                tabs,
                on_crumb: move |tgt: String| {
                    if tgt == "home" {
                        route.set(RepoRoute::Home);
                    } else if let Some(path) = tgt.strip_prefix("folder:") {
                        route.set(RepoRoute::Owner {
                            forge: f_c.clone(),
                            owner: path.to_owned(),
                        });
                    } else if tgt == "repo" {
                        route.set(RepoRoute::Repo {
                            forge: f_c.clone(),
                            owner: o_c.clone(),
                            name: n_c.clone(),
                            tab: RepoTab::Builds,
                        });
                    }
                },
            }
            match &current.active_run {
                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                _ => rsx! { div { class: "card mute", "Loading build details…" } },
            }
        };
    };

    let r_label = run_label(detail.run.number, &detail.run.id);
    let target = run_target(&detail.run);
    let run_active = is_active_status(&detail.run.status);
    let run_took = fmt_took(
        detail.run.started_at.as_deref(),
        detail.run.finished_at.as_deref(),
        run_active,
    );
    let run_took_disp = if run_took.is_empty() {
        "—"
    } else {
        &run_took
    };
    let started_stamp = detail
        .run
        .started_at
        .as_deref()
        .unwrap_or(detail.run.created_at.as_str());

    let mut sorted_jobs: Vec<JobDetail> = detail.jobs.clone();
    sorted_jobs.sort_by(|a, b| {
        job_sort_rank(&a.status)
            .cmp(&job_sort_rank(&b.status))
            .then_with(|| a.attr.cmp(&b.attr))
    });

    let (mut fail_n, mut warn_n, mut ok_n, mut none_n) = (0usize, 0usize, 0usize, 0usize);
    for j in &sorted_jobs {
        match status_tone(&j.status) {
            StatusTone::Fail => fail_n += 1,
            StatusTone::Warn => warn_n += 1,
            StatusTone::Ok => ok_n += 1,
            StatusTone::None => none_n += 1,
        }
    }
    let mut note_parts = Vec::new();
    if fail_n > 0 {
        note_parts.push(format!("{fail_n} failed"));
    }
    if warn_n > 0 {
        note_parts.push(format!("{warn_n} active/interrupted"));
    }
    if ok_n > 0 {
        note_parts.push(format!("{ok_n} ok"));
    }
    if none_n > 0 {
        note_parts.push(format!("{none_n} other"));
    }
    let mut attr_note = note_parts.join(" · ");
    let query = job_filter().trim().to_lowercase();
    let job_count = sorted_jobs.len();
    if !query.is_empty() {
        sorted_jobs.retain(|job| {
            [
                job.attr.as_str(),
                job.system.as_str(),
                job.status.as_str(),
                job.builder.as_deref().unwrap_or_default(),
                job.pin.as_deref().unwrap_or_default(),
            ]
            .iter()
            .any(|text| text.to_lowercase().contains(&query))
        });
        attr_note = format!("{} of {job_count} shown", sorted_jobs.len());
    }

    let rid_restart = detail.run.id.clone();
    let rid_restart_failed = detail.run.id.clone();
    let rid_cancel = detail.run.id.clone();
    let rid_eval = detail.run.id.clone();
    let rid_live = detail.run.id.clone();
    let rid_manifest = detail.run.id.clone();
    let rid_cmp = detail.run.id.clone();
    let parent_for_cmp = detail.run.parent_run_id.clone();
    let f_eval = forge.clone();
    let o_eval = owner.clone();
    let n_eval = name.clone();
    let c_restart = transport.clone();
    let c_restart_failed = transport.clone();
    let c_cancel = transport.clone();
    let c_live = transport.clone();
    let c_manifest = transport.clone();
    let c_cmp = transport.clone();

    let f_wf = forge.clone();
    let o_wf = owner.clone();
    let n_wf = name.clone();
    let r_wf = run_id.clone();

    let open_job_log = move |job: JobDetail| {
        let id = job.id.clone();
        route.set(RepoRoute::Log {
            forge: f_wf.clone(),
            owner: o_wf.clone(),
            name: n_wf.clone(),
            run_id: r_wf.clone(),
            attr: job.attr.clone(),
            job_id: Some(id.clone()),
            is_eval: false,
        });
    };

    rsx! {
        PageBand {
            title: format!("Build {r_label}"),
            icon: "builds".to_owned(),
            crumbs: {
                    let mut crumbs = super::folder_crumbs(&owner);
                    crumbs.push(("repo".to_owned(), name.clone()));

                    crumbs
                },
            tabs,
            on_crumb: move |tgt: String| {
                if tgt == "home" {
                    route.set(RepoRoute::Home);
                } else if let Some(path) = tgt.strip_prefix("folder:") {
                    route.set(RepoRoute::Owner {
                        forge: f_c.clone(),
                        owner: path.to_owned(),
                    });
                } else if tgt == "repo" {
                    route.set(RepoRoute::Repo {
                        forge: f_c.clone(),
                        owner: o_c.clone(),
                        name: n_c.clone(),
                        tab: RepoTab::Builds,
                    });
                }
            },
            on_tab: move |tid: String| {
                if tid == "rules" && is_admin {
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Rules,
                    });
                } else if tid == "refs" {
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Refs,
                    });
                } else if tid == "builds" {
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Builds,
                    });
                }
            },
            summary: rsx! {
                LiveStatusPill {
                    label: if live_enabled() { "Live".to_owned() } else { "Paused".to_owned() },
                    active: live_enabled(),
                    tone: if run_active { StatusTone::Warn } else { StatusTone::Ok },
                    on_toggle: move |_| live_enabled.set(!live_enabled()),
                    on_refresh: move |_| {
                        let client = c_live.clone();
                        let id = rid_live.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            st.load_run(&client, id).await;
                            store.write().active_run = st.active_run;
                        });
                    },
                }
                Badge { label: detail.run.status.clone(), tone: status_tone(&detail.run.status) }
                if detail.run.attempt > 1 {
                    Badge { label: format!("attempt #{}", detail.run.attempt), tone: StatusTone::None }
                }
                span { "{target}" }
                if let Some(ver) = run_version_tag(&detail.run) {
                    if ver != target {
                        span { class: "cast-tag",
                            Icon { name: "tag".to_owned(), size: 12 }
                            span { "{ver}" }
                        }
                    }
                }
                if !detail.run.commit.is_empty() {
                    code { title:"{detail.run.commit}", "{detail.run.commit.chars().take(10).collect::<String>()}" }
                }
                span { title:"{started_stamp}","Started {fmt_when(started_stamp)} · {run_took_disp}" }
                if is_admin || detail.run.eval_log_id.is_some() || parent_for_cmp.is_some() {
                    div { class: "actions build-controls",
                        if let Some(parent_id) = parent_for_cmp.clone() {
                            button {
                                r#type: "button",
                                class: "ghost small",
                                onclick: move |_| {
                                    compare_open.set(true);
                                    compare_state.set(LoadState::Loading);
                                    let client = c_cmp.clone();
                                    let from = parent_id.clone();
                                    let to = rid_cmp.clone();
                                    spawn(async move {
                                        let res = CastStore::default().compare_runs(&client, &from, &to).await;
                                        compare_state.set(match res {
                                            Ok(r) => LoadState::Ready(r),
                                            Err(e) => LoadState::Error(e),
                                        });
                                    });
                                },
                                "Compare parent"
                            }
                        }
                        if detail.run.eval_log_id.is_some() {
                            button {
                                r#type: "button", class: "ghost small",
                                onclick: move |_| {
                                    let id = rid_eval.clone();
                                    route.set(RepoRoute::Log {
                                        forge: f_eval.clone(),
                                        owner: o_eval.clone(),
                                        name: n_eval.clone(),
                                        run_id: id.clone(),
                                        attr: "eval".to_owned(),
                                        job_id: None,
                                        is_eval: true,
                                    });
                                },
                                "Eval log"
                            }
                        }
                        if is_admin {
                            if fail_n > 0 {
                                button {
                                    r#type: "button",
                                    class: "ghost small",
                                    onclick: move |_| {
                                        let client = c_restart_failed.clone();
                                        let id = rid_restart_failed.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st
                                                .restart_run_with_options(
                                                    &client,
                                                    &id,
                                                    RestartRunReq {
                                                        failed_only: true,
                                                        priority: None,
                                                    },
                                                )
                                                .await
                                            {
                                                Ok(res) => {
                                                    let next_id = res.redirect.filter(|v| !v.is_empty()).unwrap_or(id);
                                                    if let RepoRoute::Build { forge, owner, name, run_id } = route() {
                                                        if run_id != next_id {
                                                            route.set(RepoRoute::Build { forge, owner, name, run_id: next_id });
                                                        } else {
                                                            st.load_run(&client, next_id).await;
                                                            store.write().active_run = st.active_run;
                                                        }
                                                    }
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    },
                                    "Restart failed"
                                }
                            }
                            button {
                                r#type: "button",
                                class: "primary small",
                                onclick: move |_| {
                                    let client = c_restart.clone();
                                    let id = rid_restart.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.restart_run(&client, &id).await {
                                            Ok(res) => {
                                                let next_id = res.redirect.filter(|value| !value.is_empty()).unwrap_or(id);
                                                if let RepoRoute::Build{forge,owner,name,run_id}=route(){
                                                    if run_id!=next_id{route.set(RepoRoute::Build{forge,owner,name,run_id:next_id});}
                                                    else{st.load_run(&client,next_id).await;store.write().active_run = st.active_run;}
                                                }
                                                on_flash.call(Flash::success(res.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                },
                                "Restart build"
                            }
                            if run_active {
                                ConfirmButton {
                                    label: "Cancel build".to_owned(),
                                    class: "danger small".to_owned(),
                                    on_confirm: move |_| {
                                        let client = c_cancel.clone();
                                        let id = rid_cancel.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.cancel_run(&client, &id).await {
                                                Ok(res) => {
                                                    st.load_run(&client, id).await;
                                                    store.write().active_run = st.active_run;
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
            },
        }
        if let Some(err) = &detail.run.error {
            section { class: "set danger",
                h3 { StatusDot { tone: StatusTone::Fail } "error" }
                div { pre { "{err}" } }
            }
        }
        for w in &detail.eval_warnings {
            div { class: "flash warn",
                span { "{w.level}: {w.message} ×{w.count}" }
            }
        }
        if job_count > 6 || !query.is_empty() {
            div{class:"toolbar",halo_plugin::kit::FilterField{
                placeholder:"Filter jobs by attribute, platform, builder or status…",value:job_filter(),on_filter:move|q|job_filter.set(q)
            }}
        }
        BuildWaterfall {
            jobs: sorted_jobs.clone(),
            on_select_job: open_job_log,
        }
        section { class: "set cast-jobs",
            h3 {
                "Attributes"
                if !attr_note.is_empty() {
                    span { class: "note", "{attr_note}" }
                }
            }
            div {
                if sorted_jobs.is_empty() {
                    div { class: "empty", if job_count==0{"No jobs evaluated yet."}else{"No matching jobs."} }
                } else {
                    table { class: "record-table",
                        thead {
                            tr {
                                th { "attribute" }
                                th { "system" }
                                th { "status" }
                                th { class: "num", "Duration" }
                                th { class: "num", "" }
                            }
                        }
                        tbody {
                            for job in sorted_jobs {
                                {
                                    let jid_log = job.id.clone();
                                    let jid_redo = job.id.clone();
                                    let jid_cancel = job.id.clone();
                                    let jid_att = job.id.clone();
                                    let jid_prov = job.id.clone();
                                    let jattr_log = job.attr.clone();
                                    let jattr_redo = job.attr.clone();
                                    let jattr_att = job.attr.clone();
                                    let jattr_prov = job.attr.clone();
                                    let jactive = is_active_status(&job.status);
                                    let jtone = status_tone(&job.status);
                                    let can_download_output = matches!(
                                        job.status.as_str(),
                                        "succeeded" | "cached" | "reused"
                                    );
                                    let nar_url = format!(
                                        "/bff/v1/cast/jobs/{}/nar?format=nar",
                                        encode_segment(&job.id)
                                    );
                                    let tar_url = format!(
                                        "/bff/v1/cast/jobs/{}/nar?format=tar",
                                        encode_segment(&job.id)
                                    );
                                    let took = fmt_took(
                                        job.started_at.as_deref(),
                                        job.finished_at.as_deref(),
                                        jactive,
                                    );
                                    let pending_pub = job
                                        .publications
                                        .iter()
                                        .find(|p| {
                                            !matches!(
                                                p.status.as_str(),
                                                "" | "succeeded" | "published" | "cancelled"
                                            )
                                        })
                                        .cloned();
                                    let f_l = forge.clone();
                                    let o_l = owner.clone();
                                    let n_l = name.clone();
                                    let r_l = run_id.clone();
                                    let r_redo = run_id.clone();
                                    let r_cancel = run_id.clone();
                                    let c_redo = transport.clone();
                                    let c_jcancel = transport.clone();
                                    let c_att = transport.clone();
                                    let c_prov = transport.clone();
                                    let err_short = job.error.as_deref().map(|e| short_error(e, 240));
                                    let pub_err_short = pending_pub
                                        .as_ref()
                                        .and_then(|p| p.last_error.as_deref())
                                        .map(|e| short_error(e, 240));
                                    let reused = job.reused_from.clone();
                                    let f_re = forge.clone();
                                    let o_re = owner.clone();
                                    let n_re = name.clone();
                                    let r_re = run_id.clone();
                                    let attr_re = job.attr.clone();
                                    rsx! {
                                        tr {
                                            td { "data-label": "Attribute",
                                                StatusDot { tone: jtone }
                                                code { "{job.attr}" }
                                                if let Some(es) = err_short {
                                                    div {
                                                        class: "mute attr-error",
                                                        title: "the full error is in the log",
                                                        "{es}"
                                                    }
                                                }
                                                if let Some(pe) = pub_err_short {
                                                    div {
                                                        class: "mute attr-error",
                                                        title: "cache upload error",
                                                        "publish: {pe}"
                                                    }
                                                }
                                                if !job.artifacts.is_empty() || can_download_output {
                                                    div { class: "chips", style: "margin-top: 4px;",
                                                        for art in &job.artifacts {
                                                            {
                                                                let mut meta = Vec::new();
                                                                if art.size_bytes > 0 {
                                                                    meta.push(format_bytes(art.size_bytes));
                                                                }
                                                                if art.files > 0 {
                                                                    meta.push(format!("{} files", art.files));
                                                                }
                                                                if art.nix_linked {
                                                                    meta.push("nix".to_owned());
                                                                }
                                                                let suffix = if meta.is_empty() {
                                                                    String::new()
                                                                } else {
                                                                    format!(" ({})", meta.join(", "))
                                                                };
                                                                rsx! {
                                                                    a {
                                                                        class: "chip",
                                                                        href: "{art.download_url}",
                                                                        download: "{art.name}",
                                                                        "{art.name}{suffix}"
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        if can_download_output {
                                                            a {
                                                                class: "chip",
                                                                href: "{nar_url}",
                                                                title: "Download compressed Nix archive (.nar.zst)",
                                                                ".nar.zst"
                                                            }
                                                            a {
                                                                class: "chip",
                                                                href: "{tar_url}",
                                                                title: "Download output tarball (.tar)",
                                                                ".tar"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            td { "data-label": "System", span { class: "nowrap", "{job.system}" } }
                                            td { "data-label": "Status",
                                                Badge { label: job.status.clone(), tone: jtone }
                                                if job.cached {
                                                    " "
                                                    span { class: "mute", "cached" }
                                                }
                                                if let Some(rf) = reused {
                                                    {
                                                        let rf_run = rf.run_id.clone();
                                                        let rf_job = rf.job_id.clone();
                                                        let short_ref = rf_run
                                                            .as_deref()
                                                            .or(rf_job.as_deref())
                                                            .map(|s| &s[..s.len().min(8)])
                                                            .unwrap_or("prior");
                                                        rsx! {
                                                            " "
                                                            a {
                                                                class: "chip",
                                                                href: "#",
                                                                title: "Open reused prior build/log",
                                                                onclick: move |e| {
                                                                    e.prevent_default();
                                                                    if let Some(prior_run) = rf_run.clone() {
                                                                        route.set(RepoRoute::Build {
                                                                            forge: f_re.clone(),
                                                                            owner: o_re.clone(),
                                                                            name: n_re.clone(),
                                                                            run_id: prior_run.clone(),
                                                                        });
                                                                    } else if let Some(prior_job) = rf_job.clone() {
                                                                        route.set(RepoRoute::Log {
                                                                            forge: f_re.clone(),
                                                                            owner: o_re.clone(),
                                                                            name: n_re.clone(),
                                                                            run_id: r_re.clone(),
                                                                            attr: attr_re.clone(),
                                                                            job_id: Some(prior_job.clone()),
                                                                            is_eval: false,
                                                                        });
                                                                    }
                                                                },
                                                                "reused {short_ref}"
                                                            }
                                                        }
                                                    }
                                                }
                                                if let Some(pin) = &job.pin {
                                                    " "
                                                    span { class: "mute", "pin {pin}" }
                                                }
                                                if let Some(pp) = &pending_pub {
                                                    {
                                                        let pid = pp.id.clone();
                                                        let pid_override = pp.id.clone();
                                                        let pid_cancel = pp.id.clone();
                                                        let is_pin_conflict = pp
                                                            .last_error
                                                            .as_deref()
                                                            .is_some_and(|e| e.contains("owned by"));
                                                        let c_pub = transport.clone();
                                                        let c_pub_override = transport.clone();
                                                        let c_pub_cancel = transport.clone();
                                                        let r_pub = run_id.clone();
                                                        let r_pub_override = run_id.clone();
                                                        let r_pub_cancel = run_id.clone();
                                                        let attempts_sfx = if pp.attempts > 0 {
                                                            format!(" (#{})", pp.attempts)
                                                        } else {
                                                            String::new()
                                                        };
                                                        rsx! {
                                                            div { class: "cast-pub-row",
                                                                span { class: "mute", "publish {pp.status}{attempts_sfx}" }
                                                                if is_admin {
                                                                    if pp.status == "failed" && is_pin_conflict {
                                                                        ConfirmButton {
                                                                            label: "Override".to_owned(),
                                                                            class: "small".to_owned(),
                                                                            on_confirm: move |_| {
                                                                                let client = c_pub_override.clone();
                                                                                let id = pid_override.clone();
                                                                                let run_ref = r_pub_override.clone();
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.override_publication(&client, &id).await {
                                                                                        Ok(res) => {
                                                                                            st.load_run(&client, run_ref).await;
                                                                                            store.write().active_run = st.active_run;
                                                                                            on_flash.call(Flash::success(res.message));
                                                                                        }
                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                    }
                                                                                });
                                                                            }
                                                                        }
                                                                    }
                                                                    if pp.status == "failed" {
                                                                        button {
                                                                            r#type: "button",
                                                                            class: "ghost small",
                                                                            onclick: move |_| {
                                                                                let client = c_pub.clone();
                                                                                let id = pid.clone();
                                                                                let run_ref = r_pub.clone();
                                                                                spawn(async move {
                                                                                    let mut st = store.read().clone();
                                                                                    match st.retry_publication(&client, &id).await {
                                                                                        Ok(res) => {
                                                                                            st.load_run(&client, run_ref).await;
                                                                                            store.write().active_run = st.active_run;
                                                                                            on_flash.call(Flash::success(res.message));
                                                                                        }
                                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                    }
                                                                                });
                                                                            },
                                                                            "Retry"
                                                                        }
                                                                    }
                                                                    ConfirmButton {
                                                                        label: "Cancel".to_owned(),
                                                                        class: "danger small".to_owned(),
                                                                        on_confirm: move |_| {
                                                                            let client = c_pub_cancel.clone();
                                                                            let id = pid_cancel.clone();
                                                                            let run_ref = r_pub_cancel.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.cancel_publication(&client, &id).await {
                                                                                    Ok(res) => {
                                                                                        st.load_run(&client, run_ref).await;
                                                                                        store.write().active_run = st.active_run;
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
                                            td { "data-label": "Duration", class: "num", "{took}" }
                                            td { "data-label": "", class: "num",
                                                span { class: "actions",
                                                    button {
                                                        r#type: "button", class: "ghost small",
                                                        onclick: move |_| {
                                                            let id = jid_log.clone();
                                                            route.set(RepoRoute::Log {
                                                                forge: f_l.clone(),
                                                                owner: o_l.clone(),
                                                                name: n_l.clone(),
                                                                run_id: r_l.clone(),
                                                                attr: jattr_log.clone(),
                                                                job_id: Some(id.clone()),
                                                                is_eval: false,
                                                            });
                                                        },
                                                        "Log"
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "ghost small",
                                                        onclick: move |_| {
                                                            let id = jid_att.clone();
                                                            let attr = jattr_att.clone();
                                                            let client = c_att.clone();
                                                            attempts.set(LoadState::Loading);
                                                            selected_attempts_job.set(Some((id.clone(), attr)));
                                                            spawn(async move {
                                                                let mut st=CastStore::default();
                                                                let result=st.load_job_attempts(&client,&id).await;
                                                                if selected_attempts_job.peek().as_ref().is_some_and(|(active,_)|active==&id){
                                                                    attempts.set(match result{Ok(items)=>LoadState::Ready(items),Err(e)=>LoadState::Error(e)});
                                                                }
                                                            });
                                                        },
                                                        "Attempts ({job.attempts})"
                                                    }
                                                    if can_download_output {
                                                        button {
                                                            r#type: "button",
                                                            class: "ghost small",
                                                            onclick: move |_| {
                                                                let id = jid_prov.clone();
                                                                let attr = jattr_prov.clone();
                                                                let client = c_prov.clone();
                                                                prov_verify_state.set(None);
                                                                provenance_state.set(LoadState::Loading);
                                                                selected_prov_job.set(Some((id.clone(), attr)));
                                                                spawn(async move {
                                                                    let mut st = CastStore::default();
                                                                    let res = st.load_job_provenance(&client, &id).await;
                                                                    if selected_prov_job.peek().as_ref().is_some_and(|(active, _)| active == &id) {
                                                                        provenance_state.set(match res {
                                                                            Ok(list) => LoadState::Ready(list),
                                                                            Err(e) => LoadState::Error(e),
                                                                        });
                                                                    }
                                                                });
                                                            },
                                                            "Provenance"
                                                        }
                                                    }
                                                    if is_admin && jactive {
                                                        ConfirmButton {
                                                            label: "Cancel".to_owned(),
                                                            class: "danger small".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c_jcancel.clone();
                                                                let id = jid_cancel.clone();
                                                                let run_ref = r_cancel.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.cancel_job(&client, &id).await {
                                                                        Ok(res) => {
                                                                            st.load_run(&client, run_ref).await;
                                                                            store.write().active_run = st.active_run;
                                                                            on_flash.call(Flash::success(res.message));
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            }
                                                        }
                                                    }
                                                    if is_admin && !jactive {
                                                        button {
                                                            r#type: "button",
                                                            class: if job.status == "interrupted" || job.status == "failed" {
                                                                "small"
                                                            } else {
                                                                "ghost small"
                                                            },
                                                            onclick: move |_| {
                                                                let client = c_redo.clone();
                                                                let id = jid_redo.clone();
                                                                let attr = jattr_redo.clone();
                                                                let run_ref = r_redo.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.restart_job(&client, &id).await {
                                                                        Ok(_) => {
                                                                            st.load_run(&client, run_ref).await;
                                                                            store.write().active_run = st.active_run;
                                                                            on_flash.call(Flash::success(format!("{attr}: restart sent")));
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
                                                            if job.status == "interrupted" { "Requeue" } else { "Restart" }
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
        if let Some((att_job_id, att_job_attr)) = selected_attempts_job() {
            halo_plugin::kit::ModalLayer {
                label:"Job attempts",on_close:move |_|selected_attempts_job.set(None),
                div { class:"modal-card modal-wide cast-attempts",onclick:move|e|e.stop_propagation(),
                    div {class:"toolbar",
                        strong {"Attempts & observations"}
                        span{class:"spacer"}
                        button{r#type:"button",class:"ghost small",onclick:move |_|selected_attempts_job.set(None),"Close"}
                    }
                    code{"{att_job_attr}"}
                    if let LoadState::Error(e)=attempts(){div{class:"flash fail","{e.message}"}}
                    else if let LoadState::Ready(attempts_list)=attempts(){
                        if attempts_list.is_empty() {
                                div { class: "empty", "no attempt records found for this job" }
                            } else {
                                table { class: "record-table obs-table",
                                    thead {
                                        tr {
                                            th { "#" }
                                            th { "mode" }
                                            th { "status" }
                                            th { "builder" }
                                            th { class: "num", "duration" }
                                            th { "error / observations" }
                                        }
                                    }
                                    tbody {
                                        for att in attempts_list {
                                            {
                                                let aid = att.id.clone();
                                                let obs_opt = current.attempt_observations.get(&aid).cloned();
                                                let dur_disp = att
                                                    .duration_ms
                                                    .map(|ms| {
                                                        if ms >= 1000 {
                                                            fmt_secs_compact((ms / 1000) as i64)
                                                        } else {
                                                            format!("{ms}ms")
                                                        }
                                                    })
                                                    .unwrap_or_else(|| {
                                                        let t = fmt_took(
                                                            att.started_at.as_deref(),
                                                            att.finished_at.as_deref(),
                                                            is_active_status(&att.status),
                                                        );
                                                        if t.is_empty() { "—".to_owned() } else { t }
                                                    });
                                                let c_obs = transport.clone();
                                                let aid_load = aid.clone();
                                                let jid_for_obs = att_job_id.clone();
                                                rsx! {
                                                    tr {
                                                        td { "data-label": "Attempt", code { "#{att.ordinal}" } }
                                                        td { "data-label": "Mode",
                                                            if att.mode.is_empty() {
                                                                span { class: "mute", "—" }
                                                            } else {
                                                                Badge { label: att.mode.clone(), tone: StatusTone::None }
                                                            }
                                                        }
                                                        td { "data-label": "Status", Badge { label: att.status.clone(), tone: status_tone(&att.status) } }
                                                        td { "data-label": "Builder", "{att.builder.as_deref().unwrap_or(\"—\")}" }
                                                        td { "data-label": "Duration", class: "num", "{dur_disp}" }
                                                        td { "data-label": "Observations",
                                                            if let Some(err) = &att.error {
                                                                div { class: "reason", "{short_error(err, 220)}" }
                                                            }
                                                            if let Some(obs_list) = obs_opt {
                                                                if obs_list.is_empty() {
                                                                    span { class: "mute", "no network observations" }
                                                                } else {
                                                                    div { class: "chips", style: "margin-top: 4px;",
                                                                        for ob in obs_list {
                                                                            span { class: "obs-chip",
                                                                                code { "{ob.endpoint}" }
                                                                                if !ob.protocol.is_empty() {
                                                                                    span { class: "mute", " {ob.protocol}" }
                                                                                }
                                                                                " "
                                                                                Badge {
                                                                                    label: if ob.authorized { "authorized" } else { "unauthorized" },
                                                                                    tone: if ob.authorized { StatusTone::Ok } else { StatusTone::Fail },
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            } else {
                                                                button {
                                                                    r#type: "button",
                                                                    class: "ghost small",
                                                                    onclick: move |_| {
                                                                        let client = c_obs.clone();
                                                                        let id = aid_load.clone();
                                                                        let jid_obs = jid_for_obs.clone();
                                                                        spawn(async move {
                                                                            match CastStore::default()
                                                                                .load_attempt_observations_for_job(
                                                                                    &client,
                                                                                    &id,
                                                                                    Some(&jid_obs),
                                                                                )
                                                                                .await
                                                                            {
                                                                                Ok(obs)=>{store.write().attempt_observations.insert(id,obs);}
                                                                                Err(e)=>on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                        });
                                                                    },
                                                                    "Load observations"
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
                        }else{div{class:"mute",role:"status","Loading attempts…"}}
                }
            }
        }
        if let Some((prov_job_id, prov_job_attr)) = selected_prov_job() {
            {
                let c_verify = transport.clone();
                let jid_verify = prov_job_id.clone();
                rsx! {
                    halo_plugin::kit::ModalLayer {
                        label: "Build provenance",
                        on_close: move |_| selected_prov_job.set(None),
                        div { class: "modal-card modal-wide", onclick: move |e| e.stop_propagation(),
                            div { class: "toolbar",
                                strong { "SLSA Provenance" }
                                span { class: "spacer" }
                                button {
                                    r#type: "button",
                                    class: "ghost small",
                                    onclick: move |_| {
                                        let client = c_verify.clone();
                                        let jid = jid_verify.clone();
                                        spawn(async move {
                                            match CastStore::default()
                                                .verify_provenance(
                                                    &client,
                                                    ProvenanceVerifyReq {
                                                        job_id: Some(jid),
                                                        ..Default::default()
                                                    },
                                                )
                                                .await
                                            {
                                                Ok(v) => prov_verify_state.set(Some(v)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    },
                                    "Verify signature"
                                }
                                button { r#type: "button", class: "ghost small", onclick: move |_| selected_prov_job.set(None), "Close" }
                            }
                            code { "{prov_job_attr}" }
                            if let Some(v) = prov_verify_state() {
                                div { class: if v.valid { "flash ok" } else { "flash fail" },
                                    if v.valid { "Verified: {v.detail}" } else { "Verification failed: {v.detail}" }
                                }
                            }
                            match provenance_state() {
                                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e.message}" } },
                                LoadState::Ready(list) if list.records.is_empty() => rsx! {
                                    div { class: "empty", "No provenance attestations recorded for this job." }
                                },
                                LoadState::Ready(list) => rsx! {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "output" }
                                                th { "digest" }
                                                th { "key" }
                                                th { "predicate" }
                                            }
                                        }
                                        tbody {
                                            for rec in list.records {
                                                tr {
                                                    td { "data-label": "Output", code { "{rec.out_path}" } }
                                                    td { "data-label": "Digest", code { "{rec.subject_digest.chars().take(20).collect::<String>()}" } }
                                                    td { "data-label": "Key", "{rec.signer_key_id.as_deref().unwrap_or(\"—\")}" }
                                                    td { "data-label": "Predicate", span { class: "mute", "{rec.predicate_type}" } }
                                                }
                                            }
                                        }
                                    }
                                },
                                _ => rsx! { div { class: "mute", role: "status", "Loading provenance…" } },
                            }
                        }
                    }
                }
            }
        }
        if compare_open() {
            halo_plugin::kit::ModalLayer {
                label: "Compare runs",
                on_close: move |_| compare_open.set(false),
                div { class: "modal-card modal-wide", onclick: move |e| e.stop_propagation(),
                    div { class: "toolbar",
                        strong { "Run comparison vs parent" }
                        span { class: "spacer" }
                        button { r#type: "button", class: "ghost small", onclick: move |_| compare_open.set(false), "Close" }
                    }
                    match compare_state() {
                        LoadState::Error(e) => rsx! { div { class: "flash fail", "{e.message}" } },
                        LoadState::Ready(cmp) => rsx! {
                            div { class: "chips", style: "margin-bottom: 8px;",
                                Badge { label: format!("{} regressions", cmp.summary.regressions), tone: if cmp.summary.regressions > 0 { StatusTone::Fail } else { StatusTone::None } }
                                Badge { label: format!("{} fixes", cmp.summary.fixes), tone: if cmp.summary.fixes > 0 { StatusTone::Ok } else { StatusTone::None } }
                                Badge { label: format!("{} still failing", cmp.summary.still_failing), tone: if cmp.summary.still_failing > 0 { StatusTone::Warn } else { StatusTone::None } }
                                Badge { label: format!("{} unchanged", cmp.summary.unchanged), tone: StatusTone::None }
                            }
                            if !cmp.jobs.is_empty() {
                                table { class: "record-table",
                                    thead {
                                        tr {
                                            th { "attribute" }
                                            th { "change" }
                                            th { "from" }
                                            th { "to" }
                                        }
                                    }
                                    tbody {
                                        for cj in cmp.jobs {
                                            tr {
                                                td { "data-label": "Attribute", code { "{cj.attr}" } }
                                                td { "data-label": "Change",
                                                    Badge {
                                                        label: cj.change.clone(),
                                                        tone: match cj.change.as_str() {
                                                            "regression" => StatusTone::Fail,
                                                            "fix" => StatusTone::Ok,
                                                            "still_failing" => StatusTone::Warn,
                                                            _ => StatusTone::None,
                                                        },
                                                    }
                                                }
                                                td { "data-label": "From", "{cj.from_status.as_deref().unwrap_or(\"—\")}" }
                                                td { "data-label": "To", "{cj.to_status.as_deref().unwrap_or(\"—\")}" }
                                            }
                                        }
                                    }
                                }
                            }
                        },
                        _ => rsx! { div { class: "mute", role: "status", "Comparing runs…" } },
                    }
                }
            }
        }
        details {
            class: "reveal ghost",
            ontoggle: move |_| {
                if !manifest_opened() {
                    manifest_opened.set(true);
                    store.write().active_manifests=LoadState::Loading;
                    let client = c_manifest.clone();
                    let id = rid_manifest.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_run_manifests(&client, &id).await;
                        store.write().active_manifests=st.active_manifests;
                    });
                }
            },
            summary {
                "Evaluation manifest"
            }
            div { class: "panel",
                match &current.active_manifests {
                    LoadState::Loading => rsx! { span { class: "mute", "Loading manifests…" } },
                    LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                    LoadState::Ready(manifests) if manifests.is_empty() => {
                        rsx! { span { class: "mute", "No evaluation manifests recorded for this run." } }
                    }
                    LoadState::Ready(manifests) => rsx! {
                        for m in manifests {
                            div { class: "manifest-card",
                                div { class: "manifest-meta",
                                    if let Some(sha) = &m.lock_sha256 {
                                        span { class: "mute", "lock_sha256:" }
                                        code { "{sha}" }
                                        CopyButton { text: sha.clone(), title: "Copy lock SHA256".to_owned() }
                                    }
                                    if let Some(reason) = &m.empty_reason {
                                        Badge { label: format!("empty: {reason}"), tone: StatusTone::Warn }
                                    }
                                    if !m.disallowed_caches.is_empty() {
                                        for dc in &m.disallowed_caches {
                                            Badge { label: format!("disallowed cache: {dc}"), tone: StatusTone::Fail }
                                        }
                                    }
                                }
                                if !m.inputs.is_empty() {
                                    div { class: "chips", style: "margin: 6px 0;",
                                        for inp in &m.inputs {
                                            for (iname, node) in &inp.nodes {
                                                if node.direct {
                                                    span { class: "chip",
                                                        "{iname}"
                                                        if let Some(rev) = &node.rev {
                                                            "@"
                                                            "{rev.chars().take(7).collect::<String>()}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if !m.jobs.is_empty() {
                                    table { class: "record-table",
                                        thead {
                                            tr {
                                                th { "attribute" }
                                                th { "system" }
                                                th { "blocked_reason" }
                                                th { "candidates" }
                                                th { "alias_of" }
                                            }
                                        }
                                        tbody {
                                            for mj in &m.jobs {
                                                tr {
                                                    td { "data-label": "Attribute", code { "{mj.attr}" } }
                                                    td { "data-label": "System", "{mj.system}" }
                                                    td { "data-label": "Blocked",
                                                        if let Some(br) = &mj.blocked_reason {
                                                            Badge { label: br.clone(), tone: StatusTone::Warn }
                                                        } else {
                                                            span { class: "mute", "—" }
                                                        }
                                                    }
                                                    td { "data-label": "Candidates",
                                                        if mj.candidates.is_empty() {
                                                            span { class: "mute", "—" }
                                                        } else {
                                                            span { "{mj.candidates.join(\", \")}" }
                                                        }
                                                    }
                                                    td { "data-label": "Alias of",
                                                        if let Some(al) = &mj.alias_of {
                                                            code { "{al}" }
                                                        } else {
                                                            span { class: "mute", "—" }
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
                    LoadState::Idle => rsx! { span { class: "mute", "Expand to load evaluation manifest." } },
                }
            }
        }
    }
}

#[component]
fn LogLineRow(line: LogLine, is_match: bool, is_active_match: bool) -> Element {
    let spans = parse_ansi_spans(&line.raw);
    let mut cls = "log-line".to_owned();
    if is_active_match {
        cls.push_str(" match-active");
    } else if is_match {
        cls.push_str(" match");
    }
    if line.is_error {
        cls.push_str(" err-line");
    }
    let dom_id = format!("log-line-{}", line.line_no);
    rsx! {
        div { id: "{dom_id}", class: "{cls}",
            span { class: "log-gutter", "{line.line_no}" }
            span { class: "log-text",
                if spans.is_empty() {
                    " "
                } else {
                    for sp in spans {
                        if sp.classes.is_empty() {
                            "{sp.text}"
                        } else {
                            span { class: "{sp.classes}", "{sp.text}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn LogView(
    mut store: Signal<CastStore>,
    forge: String,
    owner: String,
    name: String,
    run_id: String,
    attr: String,
    job_id: Option<String>,
    is_eval: bool,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    log_stream: LogStreamSlot,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut search_query = use_signal(String::new);
    let mut use_regex = use_signal(|| false);
    let mut word_wrap = use_signal(|| true);
    let mut active_match_idx = use_signal(|| 0usize);
    let mut active_error_idx = use_signal(|| 0usize);
    let mut server_search = use_signal(|| Option::<LogSearchResponse>::None);
    let load_client = transport.clone();
    let load_run = run_id.clone();
    let load_job = job_id.clone();
    let slot = log_stream.clone();
    let cleanup = slot.clone();
    let mut pending = use_signal(|| true);
    use_drop(move || cleanup.close());
    use_future(move || {
        let client = load_client.clone();
        let run = load_run.clone();
        let job = load_job.clone();
        let slot = slot.clone();
        async move {
            close_log_stream(store, &slot);
            let mut state = store.peek().clone();
            if state.active_run.data().is_none_or(|d| d.run.id != run) {
                state.load_run(&client, run.clone()).await;
                store.write().active_run = state.active_run.clone();
            }
            let active = state
                .active_run
                .data()
                .is_some_and(|d| match job.as_deref() {
                    Some(id) => d
                        .jobs
                        .iter()
                        .any(|j| j.id == id && is_active_status(&j.status)),
                    None => is_active_status(&d.run.status),
                });
            let id = job.unwrap_or(run);
            let kind = if is_eval { "eval" } else { "job" };
            if active {
                open_log_stream(store, &slot, kind, id);
            } else {
                let result = if is_eval {
                    state.run_log(&client, &id).await
                } else {
                    state.job_log(&client, &id).await
                };
                let mut live = store.write();
                live.active_log_job = Some(id);
                live.active_log_kind = Some(kind.to_owned());
                live.log_buffer =
                    result.unwrap_or_else(|e| format!("Could not load log: {}", e.message));
            }
            pending.set(false);
        }
    });

    let current = store.read().clone();
    let run_num = current
        .active_run
        .data()
        .filter(|d| d.run.id == run_id)
        .and_then(|d| d.run.number);
    let label = run_label(run_num, &run_id);
    let tabs = repo_band_tabs(is_admin, RepoTab::Builds, None, false);

    let streaming = current.log_streaming;
    let raw_text = if pending() {
        "Loading log…".to_owned()
    } else if current.log_buffer.is_empty() && !streaming {
        "no log for this attribute (yet)".to_owned()
    } else {
        current.log_buffer.clone()
    };
    let plain_text = strip_ansi_plain(&raw_text);
    let blocks = parse_log_blocks(&raw_text);

    let q = search_query();
    let regex_on = use_regex();
    let regex_valid = !regex_on || is_valid_regex(&q);

    let mut match_lines: Vec<usize> = Vec::new();
    let mut error_lines: Vec<usize> = Vec::new();
    for blk in &blocks {
        match blk {
            LogBlock::Line(l) => {
                if l.is_error {
                    error_lines.push(l.line_no);
                }
                if !q.is_empty() && regex_valid && line_matches(&l.plain, &q, regex_on) {
                    match_lines.push(l.line_no);
                }
            }
            LogBlock::Group { lines, .. } => {
                for l in lines {
                    if l.is_error {
                        error_lines.push(l.line_no);
                    }
                    if !q.is_empty() && regex_valid && line_matches(&l.plain, &q, regex_on) {
                        match_lines.push(l.line_no);
                    }
                }
            }
        }
    }
    let match_set: BTreeSet<usize> = match_lines.iter().copied().collect();
    let match_total = match_lines.len();
    let current_match_line = if match_total > 0 {
        Some(match_lines[active_match_idx() % match_total])
    } else {
        None
    };
    let match_counter = if q.is_empty() {
        String::new()
    } else if !regex_valid {
        "invalid regex".to_owned()
    } else if match_total == 0 {
        "0 / 0".to_owned()
    } else {
        format!("{} / {match_total}", (active_match_idx() % match_total) + 1)
    };

    let f_c = forge.clone();
    let o_c = owner.clone();
    let n_c = name.clone();
    let r_c = run_id.clone();
    let slot_c = log_stream.clone();

    let f_b = forge.clone();
    let o_b = owner.clone();
    let n_b = name.clone();
    let r_b = run_id.clone();
    let slot_b = log_stream.clone();

    let f_t = forge.clone();
    let o_t = owner.clone();
    let n_t = name.clone();
    let slot_t = log_stream.clone();

    let stream_target = if pending() {
        None
    } else if is_eval {
        Some(run_id.clone())
    } else {
        job_id.clone()
    };
    let slot_follow = log_stream.clone();
    let text_copy = plain_text.clone();
    let text_save = plain_text;
    let save_filename = format!("{attr}.log");
    let dl_filename = save_filename.clone();
    let full_download_url = if is_eval {
        format!(
            "/bff/v1/cast/runs/{}/log?download=1",
            encode_segment(&run_id)
        )
    } else if let Some(jid) = &job_id {
        format!("/bff/v1/cast/jobs/{}/log?download=1", encode_segment(jid))
    } else {
        format!(
            "/bff/v1/cast/runs/{}/log?download=1",
            encode_segment(&run_id)
        )
    };
    let search_target_id = if is_eval {
        run_id.clone()
    } else {
        job_id.clone().unwrap_or_else(|| run_id.clone())
    };
    let search_kind = if is_eval { "run" } else { "job" };
    let c_srv_search = transport.clone();

    let ml_prev = match_lines.clone();
    let ml_next = match_lines.clone();
    let el_jump = error_lines.clone();
    let err_count = error_lines.len();
    let log_cls = if word_wrap() {
        "log-view log-wrap"
    } else {
        "log-view log-nowrap"
    };

    rsx! {
        PageBand {
            title: attr.clone(),
            icon: "attrs".to_owned(),
            small: Some("last 2000 lines".to_owned()),
            crumbs: {
                    let mut crumbs = super::folder_crumbs(&owner);
                    crumbs.push(("repo".to_owned(), name.clone()));
                    crumbs.push(("build".to_owned(), label.clone()));
                    crumbs
                },
            tabs,
            on_crumb: move |tgt: String| {
                close_log_stream(store, &slot_c);
                if tgt == "home" {
                    route.set(RepoRoute::Home);
                } else if let Some(path) = tgt.strip_prefix("folder:") {
                    route.set(RepoRoute::Owner {
                        forge: f_c.clone(),
                        owner: path.to_owned(),
                    });
                } else if tgt == "repo" {
                    route.set(RepoRoute::Repo {
                        forge: f_c.clone(),
                        owner: o_c.clone(),
                        name: n_c.clone(),
                        tab: RepoTab::Builds,
                    });
                } else if tgt == "build" {
                    route.set(RepoRoute::Build {
                        forge: f_c.clone(),
                        owner: o_c.clone(),
                        name: n_c.clone(),
                        run_id: r_c.clone(),
                    });
                }
            },
            on_tab: move |tid: String| {
                close_log_stream(store, &slot_t);
                if tid == "rules" && is_admin {
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Rules,
                    });
                } else if tid == "refs" {
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Refs,
                    });
                } else if tid == "builds" {
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Builds,
                    });
                }
            },
            summary: rsx! {
                button {
                    r#type: "button", class: "ghost small",
                    onclick: move |_| {
                        close_log_stream(store, &slot_b);
                        route.set(RepoRoute::Build {
                            forge: f_b.clone(),
                            owner: o_b.clone(),
                            name: n_b.clone(),
                            run_id: r_b.clone(),
                        });
                    },
                    "Back to build {label}"
                }
                if let Some(target_id) = stream_target {
                    button {
                        r#type: "button",
                        class: "ghost small",
                        id: "follow-btn",
                        onclick: move |_| {
                            if streaming {
                                close_log_stream(store, &slot_follow);
                            } else {
                                let kind = if is_eval { "eval" } else { "job" };
                                open_log_stream(store, &slot_follow, kind, target_id.clone());
                            }
                        },
                        if streaming { "Stop follow" } else { "Follow live" }
                    }
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        copy_with_feedback(&text_copy, on_flash, "plain log copied to clipboard");
                    },
                    "Copy"
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        download_text_file(&save_filename, &text_save);
                    },
                    "Save view"
                }
                a {
                    class: "button ghost small",
                    href: "{full_download_url}",
                    download: "{dl_filename}",
                    "Full log"
                }
            },
        }
        div { class: "log-bar",
            input {
                r#type: "search",
                class: "log-search",
                placeholder: if regex_on { "Regex search log…" } else { "Search log…" },
                value: "{search_query}",
                oninput: move |e| {
                    search_query.set(e.value());
                    active_match_idx.set(0);
                },
            }
            button {
                r#type: "button",
                class: if regex_on { "fpill on" } else { "fpill" },
                title: "Toggle regular expression search",
                aria_pressed: regex_on,
                onclick: move |_| {
                    use_regex.set(!use_regex());
                    active_match_idx.set(0);
                },
                ".*"
            }
            if !match_counter.is_empty() {
                span { class: if regex_valid { "mute log-count" } else { "reason log-count" }, "{match_counter}" }
            }
            button {
                r#type: "button",
                class: "ghost small",
                disabled: match_total == 0,
                onclick: move |_| {
                    if !ml_prev.is_empty() {
                        let next = if active_match_idx() == 0 {
                            ml_prev.len() - 1
                        } else {
                            active_match_idx() - 1
                        };
                        active_match_idx.set(next);
                        scroll_to_log_line(ml_prev[next]);
                    }
                },
                "Prev"
            }
            button {
                r#type: "button",
                class: "ghost small",
                disabled: match_total == 0,
                onclick: move |_| {
                    if !ml_next.is_empty() {
                        let next = (active_match_idx() + 1) % ml_next.len();
                        active_match_idx.set(next);
                        scroll_to_log_line(ml_next[next]);
                    }
                },
                "Next"
            }
            button {
                r#type: "button",
                class: "ghost small",
                disabled: q.trim().is_empty(),
                onclick: move |_| {
                    let client = c_srv_search.clone();
                    let target = search_target_id.clone();
                    let query_text = search_query().trim().to_owned();
                    spawn(async move {
                        match CastStore::default()
                            .search_log(&client, search_kind, &target, &query_text)
                            .await
                        {
                            Ok(resp) => server_search.set(Some(resp)),
                            Err(e) => on_flash.call(Flash::error(e.message)),
                        }
                    });
                },
                "Grep full log"
            }
            span { class: "spacer" }
            button {
                r#type: "button",
                class: if err_count > 0 { "danger small" } else { "ghost small" },
                disabled: err_count == 0,
                onclick: move |_| {
                    if !el_jump.is_empty() {
                        let idx = active_error_idx() % el_jump.len();
                        scroll_to_log_line(el_jump[idx]);
                        active_error_idx.set((idx + 1) % el_jump.len());
                    }
                },
                if err_count > 0 {
                    "Jump to error ({err_count})"
                } else {
                    "Jump to error"
                }
            }
            button {
                r#type: "button",
                class: if word_wrap() { "fpill on" } else { "fpill" },
                aria_pressed: word_wrap(),
                onclick: move |_| word_wrap.set(!word_wrap()),
                if word_wrap() { "Wrap: on" } else { "Wrap: off" }
            }
        }
        if let Some(res) = server_search() {
            section { class: "set",
                h3 {
                    "Full-log matches for \"{res.query}\""
                    span { class: "note", "{res.total_matches} total ({res.matches.len()} shown)" }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        style: "margin-left: auto;",
                        onclick: move |_| server_search.set(None),
                        "Clear"
                    }
                }
                div {
                    if res.matches.is_empty() {
                        div { class: "empty", "No matches in full log." }
                    } else {
                        table { class: "record-table",
                            tbody {
                                for m in &res.matches {
                                    tr {
                                        td { class: "num", code { "L{m.line}" } }
                                        td { code { "{m.text}" } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        div { id: "build-log", class: "{log_cls}",
            for blk in blocks {
                match blk {
                    LogBlock::Line(line) => {
                        let is_m = match_set.contains(&line.line_no);
                        let is_am = current_match_line == Some(line.line_no);
                        rsx! {
                            LogLineRow {
                                key: "l-{line.line_no}",
                                line,
                                is_match: is_m,
                                is_active_match: is_am,
                            }
                        }
                    }
                    LogBlock::Group { id, title, start_line, lines, has_error } => {
                        let group_has_match = lines.iter().any(|l| match_set.contains(&l.line_no));
                        let open_init = has_error || group_has_match;
                        let count = lines.len();
                        rsx! {
                            details { key: "g-{id}", class: "log-group", open: open_init,
                                summary {
                                    span { class: "log-gutter", "{start_line}" }
                                    strong { "{title}" }
                                    span { class: "mute", " ({count} lines)" }
                                    if has_error {
                                        " "
                                        Badge { label: "error", tone: StatusTone::Fail }
                                    }
                                }
                                for line in lines {
                                    {
                                        let is_m = match_set.contains(&line.line_no);
                                        let is_am = current_match_line == Some(line.line_no);
                                        rsx! {
                                            LogLineRow {
                                                key: "gl-{line.line_no}",
                                                line,
                                                is_match: is_m,
                                                is_active_match: is_am,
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

#[cfg(test)]
mod tests {
    #[test]
    fn short_jobs_fit_at_the_end_of_a_timeline() {
        for (start, duration) in [(0, 1000), (0, 0), (500, 100), (999, 1), (1000, 0)] {
            let (left, width) = super::timeline_bar(start, duration, 1000.0);
            assert!(width > 0.0 && left + width <= 100.0);
        }
    }
}

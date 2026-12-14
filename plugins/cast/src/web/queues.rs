//! Queues view: active builds with priority segmented control, publish queue, and build jobs.

use crate::protocol::{JobDetail, JobPublication, RepoSummary, RunDetail, is_active_status};
use crate::state::{CastStore, LoadState};
use crate::web::{
    LogStreamSlot, RepoRoute, RepoTab, close_log_stream, fmt_took, fmt_when, open_log_stream,
    plural, run_label, run_target, short_error, status_tone, when_next,
};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, LiveStatusPill, PageBand, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

const PRIORITY_OPTIONS: &[(i32, &str, &str)] = &[
    (-10, "Low", "low"),
    (0, "Normal", "norm"),
    (10, "High", "high"),
    (20, "Urgent", "urgent"),
];

fn priority_badge_info(priority: i32) -> (String, StatusTone) {
    if priority >= 20 {
        let lbl = if priority == 20 {
            "urgent".to_owned()
        } else {
            format!("urgent ({priority})")
        };
        (lbl, StatusTone::Fail)
    } else if priority > 0 {
        let lbl = if priority == 10 {
            "high".to_owned()
        } else {
            format!("high ({priority})")
        };
        (lbl, StatusTone::Warn)
    } else if priority < 0 {
        let lbl = if priority == -10 {
            "low".to_owned()
        } else {
            format!("low ({priority})")
        };
        (lbl, StatusTone::None)
    } else {
        ("normal".to_owned(), StatusTone::None)
    }
}

#[component]
pub fn QueuesPage(
    mut store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    mut local_tab_override: Signal<Option<String>>,
    mut live_enabled: Signal<bool>,
    log_stream: LogStreamSlot,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let active_entries = match &current.queues {
        LoadState::Ready(q) => q.active_runs.clone(),
        LoadState::Error(e) => {
            return rsx! {
                PageBand { title: "Queues".to_owned(), icon: "builds".to_owned() }
                div { class: "flash fail", "{e}" }
            };
        }
        _ => {
            return rsx! {
                PageBand { title: "Queues".to_owned(), icon: "builds".to_owned() }
                div { class: "card mute", "Loading queues…" }
            };
        }
    };

    let mut active_jobs: Vec<(RepoSummary, RunDetail, JobDetail, Vec<JobPublication>)> = Vec::new();
    let mut pending_pubs: Vec<(RepoSummary, RunDetail, JobDetail, JobPublication)> = Vec::new();
    let mut pub_errors = 0usize;

    for entry in &active_entries {
        for j in &entry.detail.jobs {
            let pend: Vec<JobPublication> = j
                .publications
                .iter()
                .filter(|p| {
                    !p.status.is_empty() && p.status != "succeeded" && p.status != "published"
                })
                .cloned()
                .collect();
            if is_active_status(&j.status) {
                active_jobs.push((
                    entry.repo.clone(),
                    entry.detail.clone(),
                    j.clone(),
                    pend.clone(),
                ));
            }
            for p in pend {
                if p.last_error.is_some() {
                    pub_errors += 1;
                }
                pending_pubs.push((entry.repo.clone(), entry.detail.clone(), j.clone(), p));
            }
        }
    }

    let c_refresh = transport.clone();
    let c_live_refresh = transport.clone();
    let c_stop_all = transport.clone();
    let runs_count = active_entries.len();
    let jobs_count = active_jobs.len();
    let pubs_count = pending_pubs.len();

    rsx! {
        PageBand {
            title: "Queues".to_owned(),
            icon: "builds".to_owned(),
            summary: rsx! {
                LiveStatusPill {
                    label: if live_enabled() { "Live".to_owned() } else { "Paused".to_owned() },
                    active: live_enabled(),
                    tone: if runs_count > 0 { StatusTone::Warn } else { StatusTone::Ok },
                    on_toggle: move |_| live_enabled.set(!live_enabled()),
                    on_refresh: move |_| {
                        let client = c_live_refresh.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            st.load_queues(&client).await;
                            st.refresh(&client).await;
                            store.set(st);
                        });
                    },
                }
                Badge {
                    label: plural(runs_count, "active build", "active builds"),
                    tone: if runs_count > 0 { StatusTone::Warn } else { StatusTone::None },
                }
                Badge {
                    label: plural(jobs_count, "active job", "active jobs"),
                    tone: if jobs_count > 0 { StatusTone::Warn } else { StatusTone::None },
                }
                Badge {
                    label: plural(pubs_count, "queued upload", "queued uploads"),
                    tone: if pub_errors > 0 {
                        StatusTone::Fail
                    } else if pubs_count > 0 {
                        StatusTone::Warn
                    } else {
                        StatusTone::None
                    },
                }
            },
        }
        div { class: "actions",
            button {
                r#type: "button",
                class: "btn ghost sm",
                onclick: move |_| {
                    let client = c_refresh.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_queues(&client).await;
                        st.refresh(&client).await;
                        store.set(st);
                    });
                },
                "Refresh"
            }
            if is_admin && runs_count > 0 {
                ConfirmButton {
                    label: format!("Stop all ({runs_count})"),
                    class: "danger small".to_owned(),
                    on_confirm: move |_| {
                        let client = c_stop_all.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.cancel_all_runs(&client).await {
                                Ok(res) => {
                                    st.load_queues(&client).await;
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
        section { class: "set",
            h3 {
                if runs_count > 0 { StatusDot { tone: StatusTone::Warn } }
                "Active builds"
                span { class: "note", "ordered by priority then age across queued, evaluating, building, and publishing runs" }
            }
            div {
                if active_entries.is_empty() {
                    div { class: "empty", "no active builds" }
                } else {
                    table {
                        thead {
                            tr {
                                th { "repository" }
                                th { "build" }
                                th { "priority" }
                                th { "status" }
                                th { "for" }
                                th { "progress" }
                                th { "started" }
                                th { class: "num", "elapsed" }
                                th { class: "num", "" }
                            }
                        }
                        tbody {
                            for entry in active_entries {
                                {
                                    let repo = entry.repo.clone();
                                    let detail = entry.detail.clone();
                                    let forge = if repo.forge.is_empty() {
                                        "pull_based".to_owned()
                                    } else {
                                        repo.forge.clone()
                                    };
                                    let label = run_label(detail.run.number, &detail.run.id);
                                    let target = run_target(&detail.run);
                                    let mut act_j = 0usize;
                                    let mut ok_j = 0usize;
                                    let mut fail_j = 0usize;
                                    let mut pend_p = 0usize;
                                    for j in &detail.jobs {
                                        match status_tone(&j.status) {
                                            StatusTone::Warn => act_j += 1,
                                            StatusTone::Ok => ok_j += 1,
                                            StatusTone::Fail => fail_j += 1,
                                            StatusTone::None => {}
                                        }
                                        for p in &j.publications {
                                            if !p.status.is_empty()
                                                && p.status != "succeeded"
                                                && p.status != "published"
                                            {
                                                pend_p += 1;
                                            }
                                        }
                                    }
                                    let mut parts = Vec::new();
                                    if act_j > 0 {
                                        parts.push(format!("{act_j} active"));
                                    }
                                    if pend_p > 0 {
                                        parts.push(format!("{pend_p} publish"));
                                    }
                                    if ok_j > 0 {
                                        parts.push(format!("{ok_j} ok"));
                                    }
                                    if fail_j > 0 {
                                        parts.push(format!("{fail_j} failed"));
                                    }
                                    let progress = if parts.is_empty() {
                                        "evaluating".to_owned()
                                    } else {
                                        parts.join(" · ")
                                    };
                                    let elapsed = fmt_took(
                                        detail.run.started_at.as_deref(),
                                        detail.run.finished_at.as_deref(),
                                        true,
                                    );
                                    let elapsed_disp = if elapsed.is_empty() { "—" } else { &elapsed };
                                    let f_r = forge.clone();
                                    let o_r = repo.owner.clone();
                                    let n_r = repo.name.clone();
                                    let f_b = forge.clone();
                                    let o_b = repo.owner.clone();
                                    let n_b = repo.name.clone();
                                    let rid_open = detail.run.id.clone();
                                    let rid_cancel = detail.run.id.clone();
                                    let c_open = transport.clone();
                                    let c_cancel = transport.clone();
                                    let cur_prio = detail.run.priority;
                                    let (prio_lbl, prio_tone) = priority_badge_info(cur_prio);
                                    rsx! {
                                        tr {
                                            td {
                                                a {
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        local_tab_override.set(Some("repos".to_owned()));
                                                        route.set(RepoRoute::Repo {
                                                            forge: f_r.clone(),
                                                            owner: o_r.clone(),
                                                            name: n_r.clone(),
                                                            tab: RepoTab::Builds,
                                                        });
                                                    },
                                                    "{repo.full_name}"
                                                }
                                            }
                                            td {
                                                a {
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = c_open.clone();
                                                        let id = rid_open.clone();
                                                        local_tab_override.set(Some("repos".to_owned()));
                                                        route.set(RepoRoute::Build {
                                                            forge: f_b.clone(),
                                                            owner: o_b.clone(),
                                                            name: n_b.clone(),
                                                            run_id: id.clone(),
                                                        });
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_run(&client, id).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{label}"
                                                }
                                            }
                                            td {
                                                if is_admin {
                                                    div { class: "prio-seg", aria_label: "Priority",
                                                        for (val, plbl, ptone) in PRIORITY_OPTIONS {
                                                            {
                                                                let active = *val == cur_prio;
                                                                let cls = if active {
                                                                    format!("prio-btn on prio-{ptone}")
                                                                } else {
                                                                    "prio-btn".to_owned()
                                                                };
                                                                let v = *val;
                                                                let rid_p = detail.run.id.clone();
                                                                let c_p = transport.clone();
                                                                rsx! {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "{cls}",
                                                                        aria_pressed: if active { "true" } else { "false" },
                                                                        disabled: active,
                                                                        onclick: move |_| {
                                                                            let client = c_p.clone();
                                                                            let id = rid_p.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.set_run_priority(&client, &id, v).await {
                                                                                    Ok(res) => {
                                                                                        st.load_queues(&client).await;
                                                                                        store.set(st);
                                                                                        on_flash.call(Flash::success(res.message));
                                                                                    }
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                            });
                                                                        },
                                                                        "{plbl}"
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                } else {
                                                    Badge { label: prio_lbl, tone: prio_tone }
                                                }
                                            }
                                            td { Badge { label: detail.run.status.clone(), tone: status_tone(&detail.run.status) } }
                                            td { "{target}" }
                                            td { span { class: "mute", "{progress}" } }
                                            td { span { class: "mute", "{fmt_when(&detail.run.created_at)}" } }
                                            td { class: "num", "{elapsed_disp}" }
                                            td { class: "num",
                                                if is_admin {
                                                    ConfirmButton {
                                                        label: "Stop".to_owned(),
                                                        class: "danger small".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c_cancel.clone();
                                                            let id = rid_cancel.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.cancel_run(&client, &id).await {
                                                                    Ok(res) => {
                                                                        st.load_queues(&client).await;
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
        section { class: "set",
            h3 {
                if pub_errors > 0 {
                    StatusDot { tone: StatusTone::Fail }
                } else if pubs_count > 0 {
                    StatusDot { tone: StatusTone::Warn }
                }
                "Publish queue"
                span { class: "note", "pending and retrying uploads to bank.bresilla.com" }
            }
            div {
                if pending_pubs.is_empty() {
                    div { class: "empty", "no pending cache uploads" }
                } else {
                    table {
                        thead {
                            tr {
                                th { "repository" }
                                th { "attribute" }
                                th { "cache" }
                                th { "status" }
                                th { "retry" }
                                th { class: "num", "" }
                            }
                        }
                        tbody {
                            for (repo, detail, job, pub_item) in pending_pubs {
                                {
                                    let forge = if repo.forge.is_empty() {
                                        "pull_based".to_owned()
                                    } else {
                                        repo.forge.clone()
                                    };
                                    let label = run_label(detail.run.number, &detail.run.id);
                                    let p_tone = if pub_item.last_error.is_some() {
                                        StatusTone::Fail
                                    } else {
                                        StatusTone::Warn
                                    };
                                    let cache_name = if pub_item.target_cache.is_empty() {
                                        "default"
                                    } else {
                                        pub_item.target_cache.as_str()
                                    };
                                    let attempts_sfx = if pub_item.attempts > 0 {
                                        format!(" #{}", pub_item.attempts)
                                    } else {
                                        String::new()
                                    };
                                    let err_short = pub_item
                                        .last_error
                                        .as_deref()
                                        .map(|e| short_error(e, 240));
                                    let f_b = forge.clone();
                                    let o_b = repo.owner.clone();
                                    let n_b = repo.name.clone();
                                    let rid_open = detail.run.id.clone();
                                    let rid_stop = detail.run.id.clone();
                                    let pid_retry = pub_item.id.clone();
                                    let c_open = transport.clone();
                                    let c_stop = transport.clone();
                                    let c_retry = transport.clone();
                                    rsx! {
                                        tr {
                                            td {
                                                a {
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = c_open.clone();
                                                        let id = rid_open.clone();
                                                        local_tab_override.set(Some("repos".to_owned()));
                                                        route.set(RepoRoute::Build {
                                                            forge: f_b.clone(),
                                                            owner: o_b.clone(),
                                                            name: n_b.clone(),
                                                            run_id: id.clone(),
                                                        });
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_run(&client, id).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{repo.full_name}"
                                                }
                                                " "
                                                span { class: "mute", "{label}" }
                                            }
                                            td {
                                                code { "{job.attr}" }
                                                if let Some(es) = err_short {
                                                    div { class: "mute attr-error", "{es}" }
                                                }
                                            }
                                            td {
                                                code { "{cache_name}" }
                                                if let Some(pin) = &pub_item.pin_name {
                                                    " "
                                                    span { class: "mute", "pin {pin}" }
                                                }
                                            }
                                            td { Badge { label: format!("{}{attempts_sfx}", pub_item.status), tone: p_tone } }
                                            td { span { class: "mute", "{when_next(pub_item.next_attempt_at.as_deref())}" } }
                                            td { class: "num",
                                                if is_admin {
                                                    span { class: "actions",
                                                        if pub_item.status == "failed" {
                                                            button {
                                                                r#type: "button",
                                                                class: "ghost small",
                                                                onclick: move |_| {
                                                                    let client = c_retry.clone();
                                                                    let id = pid_retry.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.retry_publication(&client, &id).await {
                                                                            Ok(res) => {
                                                                                st.load_queues(&client).await;
                                                                                store.set(st);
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
                                                            label: "Stop run".to_owned(),
                                                            class: "danger small".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c_stop.clone();
                                                                let id = rid_stop.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.cancel_run(&client, &id).await {
                                                                        Ok(res) => {
                                                                            st.load_queues(&client).await;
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
        }
        section { class: "set",
            h3 {
                if jobs_count > 0 { StatusDot { tone: StatusTone::Warn } }
                "Build jobs"
            }
            div {
                if active_jobs.is_empty() {
                    div { class: "empty", "no active jobs" }
                } else {
                    table {
                        thead {
                            tr {
                                th { "repository" }
                                th { "attribute" }
                                th { "system" }
                                th { "builder" }
                                th { "status" }
                                th { class: "num", "elapsed" }
                                th { class: "num", "" }
                            }
                        }
                        tbody {
                            for (repo, detail, job, pend) in active_jobs {
                                {
                                    let forge = if repo.forge.is_empty() {
                                        "pull_based".to_owned()
                                    } else {
                                        repo.forge.clone()
                                    };
                                    let label = run_label(detail.run.number, &detail.run.id);
                                    let jtone = status_tone(&job.status);
                                    let elapsed = fmt_took(
                                        job.started_at.as_deref(),
                                        job.finished_at.as_deref(),
                                        true,
                                    );
                                    let elapsed_disp = if elapsed.is_empty() { "—" } else { &elapsed };
                                    let f_b = forge.clone();
                                    let o_b = repo.owner.clone();
                                    let n_b = repo.name.clone();
                                    let f_l = forge.clone();
                                    let o_l = repo.owner.clone();
                                    let n_l = repo.name.clone();
                                    let rid_open = detail.run.id.clone();
                                    let rid_log = detail.run.id.clone();
                                    let rid_stop = detail.run.id.clone();
                                    let jid_log = job.id.clone();
                                    let jattr_log = job.attr.clone();
                                    let jactive = is_active_status(&job.status);
                                    let c_open = transport.clone();
                                    let c_log = transport.clone();
                                    let c_stop = transport.clone();
                                    let slot_l = log_stream.clone();
                                    rsx! {
                                        tr {
                                            td {
                                                a {
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        let client = c_open.clone();
                                                        let id = rid_open.clone();
                                                        local_tab_override.set(Some("repos".to_owned()));
                                                        route.set(RepoRoute::Build {
                                                            forge: f_b.clone(),
                                                            owner: o_b.clone(),
                                                            name: n_b.clone(),
                                                            run_id: id.clone(),
                                                        });
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            st.load_run(&client, id).await;
                                                            store.set(st);
                                                        });
                                                    },
                                                    "{repo.full_name}"
                                                }
                                                " "
                                                span { class: "mute", "{label}" }
                                            }
                                            td {
                                                StatusDot { tone: jtone }
                                                code { "{job.attr}" }
                                            }
                                            td { span { class: "nowrap", "{job.system}" } }
                                            td {
                                                if let Some(bname) = &job.builder {
                                                    "{bname}"
                                                } else {
                                                    span { class: "mute", "—" }
                                                }
                                            }
                                            td {
                                                Badge { label: job.status.clone(), tone: jtone }
                                                if let Some(first_pub) = pend.first() {
                                                    " "
                                                    span { class: "mute", "publish {first_pub.status}" }
                                                }
                                            }
                                            td { class: "num", "{elapsed_disp}" }
                                            td { class: "num",
                                                span { class: "actions",
                                                    a {
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let id = jid_log.clone();
                                                            let rid = rid_log.clone();
                                                            local_tab_override.set(Some("repos".to_owned()));
                                                            route.set(RepoRoute::Log {
                                                                forge: f_l.clone(),
                                                                owner: o_l.clone(),
                                                                name: n_l.clone(),
                                                                run_id: rid.clone(),
                                                                attr: jattr_log.clone(),
                                                                job_id: Some(id.clone()),
                                                                is_eval: false,
                                                            });
                                                            if jactive {
                                                                open_log_stream(store, &slot_l, "job", id);
                                                            } else {
                                                                close_log_stream(store, &slot_l);
                                                                let client = c_log.clone();
                                                                spawn(async move {
                                                                    let st = store.read().clone();
                                                                    let text = st
                                                                        .job_log(&client, &id)
                                                                        .await
                                                                        .unwrap_or_else(|_| "no log for this attribute (yet)".to_owned());
                                                                    let mut w = store.write();
                                                                    w.active_log_job = Some(id);
                                                                    w.active_log_kind = Some("job".to_owned());
                                                                    w.log_buffer = text;
                                                                    w.log_streaming = false;
                                                                });
                                                            }
                                                        },
                                                        "log"
                                                    }
                                                    if is_admin {
                                                        ConfirmButton {
                                                            label: "Stop run".to_owned(),
                                                            class: "danger small".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c_stop.clone();
                                                                let id = rid_stop.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.cancel_run(&client, &id).await {
                                                                        Ok(res) => {
                                                                            st.load_queues(&client).await;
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
        }
    }
}

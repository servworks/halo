//! Queues view: active builds with priority segmented control, publish queue, and build jobs.

use crate::protocol::{
    JobDetail, JobPublication, QueuesState, RepoSummary, RetryFailedPublicationsReq, RunSummary,
    is_active_status,
};
use crate::state::CastStore;
use crate::web::{
    RepoRoute, RepoTab, fmt_took, fmt_when, run_label, run_target, run_version_tag, short_error,
    status_tone, when_next,
};
use dioxus::prelude::*;
use halo_core::HaloTransportExt;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, LiveStatusPill, PageBand, StatusDot},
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
    section: String,
    on_section: EventHandler<String>,
    mut store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    mut live_enabled: Signal<bool>,
    feed_tick: Signal<u64>,
    live_clock: Signal<u64>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let _tick = live_clock();
    let client = transport.clone();
    let mut queues = use_resource(move || {
        let client = client.clone();
        async move { client.get_json::<QueuesState>("/bff/v1/cast/queues").await }
    });
    let mut last_tick = use_signal(|| *feed_tick.peek());
    use_effect(move || {
        let tick = feed_tick();
        if tick != *last_tick.peek() && queues.finished() {
            last_tick.set(tick);
            queues.restart();
        }
    });
    let queues_state = match &*queues.read() {
        Some(Ok(q)) => q.clone(),
        Some(Err(e)) => {
            return rsx! {
                PageBand { title: "Queues".to_owned(), icon: "builds".to_owned() }
                div { class: "flash fail", role: "alert", "Could not load queues. {e.message}" }
                button { onclick: move |_| queues.restart(), "Retry" }
            };
        }
        None => {
            return rsx! {
                PageBand { title: "Queues".to_owned(), icon: "builds".to_owned() }
                div { class: "card mute", role: "status", "Loading queues…" }
            };
        }
    };
    let active_entries = queues_state.active_runs.clone();
    let builder_slots = queues_state.builders.clone();
    let queue_publications = queues_state.publications.clone();

    let mut active_jobs: Vec<(RepoSummary, RunSummary, JobDetail, Vec<JobPublication>)> =
        Vec::new();
    let mut pending_pubs: Vec<(RepoSummary, RunSummary, JobDetail, JobPublication)> = Vec::new();
    let mut seen_pub_ids = std::collections::BTreeSet::new();
    let mut pub_errors = 0usize;

    for entry in &active_entries {
        for j in &entry.detail.jobs {
            let pend: Vec<JobPublication> = j
                .publications
                .iter()
                .filter(|p| {
                    !matches!(
                        p.status.as_str(),
                        "" | "succeeded" | "published" | "cancelled"
                    )
                })
                .cloned()
                .collect();
            if is_active_status(&j.status) {
                active_jobs.push((
                    entry.repo.clone(),
                    entry.detail.run.clone(),
                    j.clone(),
                    pend.clone(),
                ));
            }
            for p in pend {
                if !p.id.is_empty() {
                    seen_pub_ids.insert(p.id.clone());
                }
                if p.last_error.is_some() || p.status == "failed" {
                    pub_errors += 1;
                }
                pending_pubs.push((entry.repo.clone(), entry.detail.run.clone(), j.clone(), p));
            }
        }
    }
    let extra_pubs: Vec<_> = queue_publications
        .into_iter()
        .filter(|p| {
            !matches!(
                p.status.as_str(),
                "" | "succeeded" | "published" | "cancelled"
            ) && (p.id.is_empty() || !seen_pub_ids.contains(&p.id))
        })
        .collect();
    for p in &extra_pubs {
        if p.last_error.is_some() || p.status == "failed" {
            pub_errors += 1;
        }
    }

    let c_stop_all = transport.clone();
    let c_retry_all_pubs = transport.clone();
    let c_cancel_all_pubs = transport.clone();
    let runs_count = active_entries.len();
    let jobs_count = active_jobs.len();
    let pubs_count = pending_pubs.len() + extra_pubs.len();
    let page = match section.as_str() {
        "builds" | "jobs" | "uploads" => section.as_str(),
        _ => "all",
    };
    let mut tabs = halo_plugin::kit::BandTab::sections(
        page,
        &[
            ("all", "Overview", "overview"),
            ("builds", "Builds", "builds"),
            ("jobs", "Jobs", "cpu"),
            ("uploads", "Uploads", "push"),
        ],
    );
    for (item, count) in tabs
        .iter_mut()
        .skip(1)
        .zip([runs_count, jobs_count, pubs_count])
    {
        item.count = Some(count.to_string());
        if item.id == "uploads" && pub_errors > 0 {
            item.tone = StatusTone::Fail;
        }
    }

    rsx! {
        PageBand {
            title: "Queues".to_owned(),
            icon: "builds".to_owned(),
            tabs,on_tab: move |id: String| on_section.call(if id == "all"{"queues".into()} else {format!("queues:{id}")}),
            summary: rsx! {
                LiveStatusPill {
                    label: if live_enabled() { "Live".to_owned() } else { "Paused".to_owned() },
                    active: live_enabled(),
                    tone: if runs_count > 0 { StatusTone::Warn } else { StatusTone::Ok },
                    on_toggle: move |_| live_enabled.set(!live_enabled()),
                    on_refresh: move |_| queues.restart(),
                }
                if is_admin && runs_count > 1 && (page == "all" || page == "builds") {
                    div { class: "actions",
                        ConfirmButton {
                            label: format!("Cancel all ({runs_count})"),
                            class: "danger small".to_owned(),
                            on_confirm: move |_| {
                                let client = c_stop_all.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.cancel_all_runs(&client).await {
                                        Ok(res) => {
                                            queues.restart();
                                            store.write().overview = st.overview;
                                            on_flash.call(Flash::success(res.message));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        }
                    }
                }
            },
        }
        if page == "all" && !builder_slots.is_empty() {
            section { class: "set cast-queue",
                h3 {
                    "Builder slots"
                    span { class: "note", "{builder_slots.len()} machines" }
                }
                div {
                    table { class: "record-table",
                        thead {
                            tr {
                                th { "builder" }
                                th { "systems" }
                                th { "state" }
                                th { class: "num", "Slots" }
                            }
                        }
                        tbody {
                            for b in &builder_slots {
                                {
                                    let b_tone = if !b.enabled {
                                        StatusTone::None
                                    } else if b.draining {
                                        StatusTone::Warn
                                    } else if b.reachable {
                                        StatusTone::Ok
                                    } else {
                                        StatusTone::Fail
                                    };
                                    let b_label = if !b.enabled {
                                        "disabled"
                                    } else if b.draining {
                                        "draining"
                                    } else if b.reachable {
                                        "ready"
                                    } else {
                                        "unreachable"
                                    };
                                    rsx! {
                                        tr {
                                            td { "data-label": "Builder",
                                                StatusDot { tone: b_tone }
                                                strong { "{b.name}" }
                                            }
                                            td { "data-label": "Systems",
                                                if b.systems.is_empty() {
                                                    span { class: "mute", "—" }
                                                } else {
                                                    span { "{b.systems.join(\", \")}" }
                                                }
                                            }
                                            td { "data-label": "State",
                                                Badge { label: b_label.to_owned(), tone: b_tone }
                                                if let Some(err) = &b.last_error {
                                                    " "
                                                    span { class: "mute", "{short_error(err, 80)}" }
                                                }
                                            }
                                            td { "data-label": "Slots", class: "num",
                                                "{b.active_jobs} / {b.max_jobs} active · {b.free_slots} free"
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
        if page == "all" || page == "builds" {
            section { class: "set cast-queue",
                h3 {
                    if runs_count > 0 { StatusDot { tone: StatusTone::Warn } }
                    "Active builds"
                    span { class: "note", "By priority, then oldest first" }
                }
                div {
                    if active_entries.is_empty() {
                        div { class: "empty", "no active builds" }
                    } else {
                        table { class: "record-table",
                            thead {
                                tr {
                                    th { "repository" }
                                    th { "build" }
                                    th { "priority" }
                                    th { "status" }
                                    th { "Target" }
                                    th { "progress" }
                                    th { "started" }
                                    th { class: "num", "Elapsed" }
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
                                                if !matches!(
                                                    p.status.as_str(),
                                                    "" | "succeeded" | "published" | "cancelled"
                                                ) {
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
                                            detail.run.status.clone()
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
                                        let c_cancel = transport.clone();
                                        let cur_prio = detail.run.priority;
                                        let (prio_lbl, prio_tone) = priority_badge_info(cur_prio);
                                        rsx! {
                                            tr { class: "open-row",
                                                td { "data-label": "Repository",
                                                    a {
                                                        href: "#tab=repo:{repo.full_name}",
                                                        onclick: move |e| {
                                                            e.prevent_default();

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
                                                td { "data-label": "Build",
                                                    a {
                                                        class: "row-target",
                                                        href: "#tab=build:{rid_open}:{repo.full_name}",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let id = rid_open.clone();

                                                            route.set(RepoRoute::Build {
                                                                forge: f_b.clone(),
                                                                owner: o_b.clone(),
                                                                name: n_b.clone(),
                                                                run_id: id.clone(),
                                                            });
                                                        },
                                                        "{label}"
                                                    }
                                                }
                                                td { "data-label": "Priority",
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
                                                                                            queues.restart();
                                                                                            store.write().overview = st.overview;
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
                                                td { "data-label": "Status", Badge { label: detail.run.status.clone(), tone: status_tone(&detail.run.status) } }
                                                td { "data-label": "Target",
                                                    "{target}"
                                                    if let Some(ver) = run_version_tag(&detail.run) {
                                                        if ver != target {
                                                            " "
                                                            span { class: "cast-tag",
                                                                Icon { name: "tag".to_owned(), size: 12 }
                                                                span { "{ver}" }
                                                            }
                                                        }
                                                    }
                                                }
                                                td { "data-label": "Progress", span { class: "mute", "{progress}" } }
                                                td { "data-label": "Started", span { class: "mute", "{fmt_when(&detail.run.created_at)}" } }
                                                td { "data-label": "Elapsed", class: "num", "{elapsed_disp}" }
                                                td { "data-label": "", class: "num",
                                                    if is_admin {
                                                        ConfirmButton {
                                                            label: "Cancel".to_owned(),
                                                            class: "danger small".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = c_cancel.clone();
                                                                let id = rid_cancel.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.cancel_run(&client, &id).await {
                                                                        Ok(res) => {
                                                                            queues.restart();
                                                                            store.write().overview = st.overview;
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
        if page == "all" || page == "jobs"{
            section { class: "set cast-queue",
                h3 {
                    if jobs_count > 0 { StatusDot { tone: StatusTone::Warn } }
                    "Build jobs"
                }
                div {
                    if active_jobs.is_empty() {
                        div { class: "empty", "no active jobs" }
                    } else {
                        table { class: "record-table",
                            thead {
                                tr {
                                    th { "repository" }
                                    th { "attribute" }
                                    th { "system" }
                                    th { "builder" }
                                    th { "status" }
                                    th { class: "num", "Elapsed" }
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
                                        let label = run_label(detail.number, &detail.id);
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
                                        let rid_open = detail.id.clone();
                                        let rid_log = detail.id.clone();
                                        let jid_cancel = job.id.clone();
                                        let jid_log = job.id.clone();
                                        let jattr_log = job.attr.clone();
                                        let c_stop = transport.clone();
                                        rsx! {
                                            tr { class: "open-row",
                                                td { "data-label": "Repository",
                                                    a {
                                                        class: "row-target",
                                                        href: "#tab=build:{rid_open}:{repo.full_name}",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let id = rid_open.clone();

                                                            route.set(RepoRoute::Build {
                                                                forge: f_b.clone(),
                                                                owner: o_b.clone(),
                                                                name: n_b.clone(),
                                                                run_id: id.clone(),
                                                            });
                                                        },
                                                        "{repo.full_name}"
                                                    }
                                                    " "
                                                    span { class: "mute", "{label}" }
                                                }
                                                td { "data-label": "Attribute",
                                                    StatusDot { tone: jtone }
                                                    code { "{job.attr}" }
                                                }
                                                td { "data-label": "System", span { class: "nowrap", "{job.system}" } }
                                                td { "data-label": "Builder",
                                                    if let Some(bname) = &job.builder {
                                                        "{bname}"
                                                    } else {
                                                        span { class: "mute", "—" }
                                                    }
                                                }
                                                td { "data-label": "Status",
                                                    Badge { label: job.status.clone(), tone: jtone }
                                                    if let Some(first_pub) = pend.first() {
                                                        " "
                                                        span { class: "mute", "publish {first_pub.status}" }
                                                    }
                                                }
                                                td { "data-label": "Elapsed", class: "num", "{elapsed_disp}" }
                                                td { "data-label": "", class: "num",
                                                    span { class: "actions",
                                                        button {
                                                            r#type: "button", class: "ghost small",
                                                            onclick: move |_| {
                                                                let id = jid_log.clone();
                                                                let rid = rid_log.clone();

                                                                route.set(RepoRoute::Log {
                                                                    forge: f_l.clone(),
                                                                    owner: o_l.clone(),
                                                                    name: n_l.clone(),
                                                                    run_id: rid.clone(),
                                                                    attr: jattr_log.clone(),
                                                                    job_id: Some(id.clone()),
                                                                    is_eval: false,
                                                                });
                                                            },
                                                            "Log"
                                                        }
                                                        if is_admin {
                                                            ConfirmButton {
                                                                label: "Cancel".to_owned(),
                                                                class: "danger small".to_owned(),
                                                                on_confirm: move |_| {
                                                                    let client = c_stop.clone();
                                                                    let id = jid_cancel.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.cancel_job(&client, &id).await {
                                                                            Ok(res) => {
                                                                                queues.restart();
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
        if page == "all" || page == "uploads" {
            section { class: "set cast-queue",
                h3 {
                    if pub_errors > 0 {
                        StatusDot { tone: StatusTone::Fail }
                    } else if pubs_count > 0 {
                        StatusDot { tone: StatusTone::Warn }
                    }
                    "Uploads"
                    span { class: "note", "Pending and retrying uploads" }
                    if is_admin && pub_errors > 0 {
                        span { class: "actions", style: "margin-left: auto;",
                            button {
                                r#type: "button",
                                class: "ghost small",
                                onclick: move |_| {
                                    let client = c_retry_all_pubs.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st
                                            .retry_failed_publications(
                                                &client,
                                                RetryFailedPublicationsReq::default(),
                                            )
                                            .await
                                        {
                                            Ok(res) => {
                                                queues.restart();
                                                on_flash.call(Flash::success(res.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                },
                                "Retry failed ({pub_errors})"
                            }
                            ConfirmButton {
                                label: format!("Cancel failed ({pub_errors})"),
                                class: "danger small".to_owned(),
                                on_confirm: move |_| {
                                    let client = c_cancel_all_pubs.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st
                                            .cancel_failed_publications(
                                                &client,
                                                RetryFailedPublicationsReq::default(),
                                            )
                                            .await
                                        {
                                            Ok(res) => {
                                                queues.restart();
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
                div {
                    if pending_pubs.is_empty() && extra_pubs.is_empty() {
                        div { class: "empty", "no pending cache uploads" }
                    } else {
                        table { class: "record-table",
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
                                        let label = run_label(detail.number, &detail.id);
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
                                        let rid_open = detail.id.clone();
                                        let pid_retry = pub_item.id.clone();
                                        let pid_override = pub_item.id.clone();
                                        let pid_cancel = pub_item.id.clone();
                                        let is_pin_conflict = pub_item
                                            .last_error
                                            .as_deref()
                                            .is_some_and(|e| e.contains("owned by"));
                                        let c_cancel = transport.clone();
                                        let c_override = transport.clone();
                                        let c_retry = transport.clone();
                                        rsx! {
                                            tr { class: "open-row",
                                                td { "data-label": "Repository",
                                                    a {
                                                        class: "row-target",
                                                        href: "#tab=build:{rid_open}:{repo.full_name}",
                                                        onclick: move |e| {
                                                            e.prevent_default();
                                                            let id = rid_open.clone();

                                                            route.set(RepoRoute::Build {
                                                                forge: f_b.clone(),
                                                                owner: o_b.clone(),
                                                                name: n_b.clone(),
                                                                run_id: id.clone(),
                                                            });
                                                        },
                                                        "{repo.full_name}"
                                                    }
                                                    " "
                                                    span { class: "mute", "{label}" }
                                                }
                                                td { "data-label": "Attribute",
                                                    code { "{job.attr}" }
                                                    if let Some(es) = err_short {
                                                        div { class: "mute attr-error", "{es}" }
                                                    }
                                                }
                                                td { "data-label": "Cache",
                                                    code { "{cache_name}" }
                                                    if let Some(pin) = &pub_item.pin_name {
                                                        " "
                                                        span { class: "mute", "pin {pin}" }
                                                    }
                                                }
                                                td { "data-label": "Status", Badge { label: format!("{}{attempts_sfx}", pub_item.status), tone: p_tone } }
                                                td { "data-label": "Retry", span { class: "mute", "{when_next(pub_item.next_attempt_at.as_deref())}" } }
                                                td { "data-label": "", class: "num",
                                                    if is_admin {
                                                        span { class: "actions",
                                                            if pub_item.status == "failed" && is_pin_conflict {
                                                                ConfirmButton {
                                                                    label: "Override".to_owned(),
                                                                    class: "small".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c_override.clone();
                                                                        let id = pid_override.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.override_publication(&client, &id).await {
                                                                                Ok(res) => {
                                                                                    queues.restart();
                                                                                    on_flash.call(Flash::success(res.message));
                                                                                }
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                        });
                                                                    }
                                                                }
                                                            }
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
                                                                                    queues.restart();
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
                                                                    let client = c_cancel.clone();
                                                                    let id = pid_cancel.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.cancel_publication(&client, &id).await {
                                                                            Ok(res) => {
                                                                                queues.restart();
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
                                for pub_item in extra_pubs {
                                    {
                                        let p_tone = if pub_item.last_error.is_some() || pub_item.status == "failed" {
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
                                        let pid_retry = pub_item.id.clone();
                                        let pid_override = pub_item.id.clone();
                                        let pid_cancel = pub_item.id.clone();
                                        let is_pin_conflict = pub_item
                                            .last_error
                                            .as_deref()
                                            .is_some_and(|e| e.contains("owned by"));
                                        let c_retry = transport.clone();
                                        let c_override = transport.clone();
                                        let c_cancel = transport.clone();
                                        rsx! {
                                            tr {
                                                td { "data-label": "Repository",
                                                    "{pub_item.repo.as_deref().unwrap_or(\"—\")}"
                                                }
                                                td { "data-label": "Attribute",
                                                    code { "{pub_item.attr.as_deref().unwrap_or(&pub_item.job_id)}" }
                                                    if let Some(es) = err_short {
                                                        div { class: "mute attr-error", "{es}" }
                                                    }
                                                }
                                                td { "data-label": "Cache",
                                                    code { "{cache_name}" }
                                                    if let Some(pin) = &pub_item.pin_name {
                                                        " "
                                                        span { class: "mute", "pin {pin}" }
                                                    }
                                                }
                                                td { "data-label": "Status", Badge { label: format!("{}{attempts_sfx}", pub_item.status), tone: p_tone } }
                                                td { "data-label": "Retry", span { class: "mute", "{when_next(pub_item.next_attempt_at.as_deref())}" } }
                                                td { "data-label": "", class: "num",
                                                    if is_admin {
                                                        span { class: "actions",
                                                            if pub_item.status == "failed" && is_pin_conflict {
                                                                ConfirmButton {
                                                                    label: "Override".to_owned(),
                                                                    class: "small".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c_override.clone();
                                                                        let id = pid_override.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.override_publication(&client, &id).await {
                                                                                Ok(res) => {
                                                                                    queues.restart();
                                                                                    on_flash.call(Flash::success(res.message));
                                                                                }
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                        });
                                                                    }
                                                                }
                                                            }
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
                                                                                    queues.restart();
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
                                                                    let client = c_cancel.clone();
                                                                    let id = pid_cancel.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.cancel_publication(&client, &id).await {
                                                                            Ok(res) => {
                                                                                queues.restart();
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
}

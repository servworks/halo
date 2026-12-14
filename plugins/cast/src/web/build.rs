//! Build Detail view and Dedicated Log view (job logs + eval logs, live follow, copy & save).

use crate::protocol::{JobDetail, is_active_status};
use crate::state::{CastStore, LoadState};
use crate::web::{
    LogStreamSlot, RepoRoute, RepoTab, close_log_stream, download_text_file, fmt_took, fmt_when,
    open_log_stream, repo_band_tabs, run_label, run_target, short_error, status_tone,
};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, PageBand, StatusDot, copy_to_clipboard},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

fn job_sort_rank(status: &str) -> u8 {
    match status_tone(status) {
        StatusTone::Fail => 0,
        StatusTone::Warn => 1,
        StatusTone::None => 2,
        StatusTone::Ok => 3,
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
    log_stream: LogStreamSlot,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let full_name = format!("{owner}/{name}");
    let tabs = repo_band_tabs(is_admin, RepoTab::Builds, None, false);

    let f_c = forge.clone();
    let o_c = owner.clone();
    let n_c = name.clone();
    let f_t = forge.clone();
    let o_t = owner.clone();
    let n_t = name.clone();
    let full_t = full_name.clone();
    let c_t = transport.clone();

    let LoadState::Ready(detail) = &current.active_run else {
        return rsx! {
            PageBand {
                title: "Build".to_owned(),
                icon: "builds".to_owned(),
                crumbs: vec![
                    ("home".to_owned(), "Repositories".to_owned()),
                    ("owner".to_owned(), owner.clone()),
                    ("repo".to_owned(), name.clone()),
                ],
                tabs,
                on_crumb: move |tgt: String| {
                    if tgt == "home" {
                        route.set(RepoRoute::Home);
                    } else if tgt == "owner" {
                        route.set(RepoRoute::Owner {
                            forge: f_c.clone(),
                            owner: o_c.clone(),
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
        note_parts.push(format!("{warn_n} building"));
    }
    if ok_n > 0 {
        note_parts.push(format!("{ok_n} ok"));
    }
    if none_n > 0 {
        note_parts.push(format!("{none_n} other"));
    }
    let attr_note = note_parts.join(" · ");

    let rid_restart = detail.run.id.clone();
    let rid_cancel = detail.run.id.clone();
    let rid_eval = detail.run.id.clone();
    let f_eval = forge.clone();
    let o_eval = owner.clone();
    let n_eval = name.clone();
    let c_restart = transport.clone();
    let c_cancel = transport.clone();
    let c_eval = transport.clone();
    let eval_slot = log_stream.clone();

    rsx! {
        PageBand {
            title: format!("Build {r_label}"),
            icon: "builds".to_owned(),
            crumbs: vec![
                ("home".to_owned(), "Repositories".to_owned()),
                ("owner".to_owned(), owner.clone()),
                ("repo".to_owned(), name.clone()),
            ],
            tabs,
            on_crumb: move |tgt: String| {
                if tgt == "home" {
                    route.set(RepoRoute::Home);
                } else if tgt == "owner" {
                    route.set(RepoRoute::Owner {
                        forge: f_c.clone(),
                        owner: o_c.clone(),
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
                    let client = c_t.clone();
                    let full = full_t.clone();
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Rules,
                    });
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_repo_rules(&client, &full).await;
                        store.set(st);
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
                Badge { label: detail.run.status.clone(), tone: status_tone(&detail.run.status) }
                span { "{target}" }
                if !detail.run.commit.is_empty() {
                    code { "{detail.run.commit}" }
                }
                span { "started {fmt_when(started_stamp)}" }
                span { "took {run_took_disp}" }
                if detail.run.eval_log_id.is_some() {
                    a {
                        href: "#",
                        onclick: move |e| {
                            e.prevent_default();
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
                            if run_active {
                                open_log_stream(store, &eval_slot, "eval", id);
                            } else {
                                close_log_stream(store, &eval_slot);
                                let client = c_eval.clone();
                                spawn(async move {
                                    let st = store.read().clone();
                                    let text = st
                                        .run_log(&client, &id)
                                        .await
                                        .unwrap_or_else(|_| "no eval log (yet)".to_owned());
                                    let mut w = store.write();
                                    w.active_log_job = Some(id);
                                    w.active_log_kind = Some("eval".to_owned());
                                    w.log_buffer = text;
                                    w.log_streaming = false;
                                });
                            }
                        },
                        "eval log"
                    }
                }
            },
        }
        if is_admin {
            div { class: "actions",
                button {
                    r#type: "button",
                    class: "small",
                    onclick: move |_| {
                        let client = c_restart.clone();
                        let id = rid_restart.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.restart_run(&client, &id).await {
                                Ok(res) => {
                                    let next_id = res.redirect.clone().unwrap_or(id);
                                    st.load_run(&client, next_id).await;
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
                    class: "danger small".to_owned(),
                    on_confirm: move |_| {
                        let client = c_cancel.clone();
                        let id = rid_cancel.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.cancel_run(&client, &id).await {
                                Ok(res) => {
                                    st.load_run(&client, id).await;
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
        for w in &detail.eval_warnings {
            div { class: "flash warn",
                span { "{w.level}: {w.message} ×{w.count}" }
            }
        }
        section { class: "set",
            h3 {
                "Attributes"
                if !attr_note.is_empty() {
                    span { class: "note", "{attr_note}" }
                }
            }
            div {
                if sorted_jobs.is_empty() {
                    div { class: "empty", "nothing evaluated yet" }
                } else {
                    table {
                        thead {
                            tr {
                                th { "attribute" }
                                th { "system" }
                                th { "status" }
                                th { class: "num", "took" }
                                th { class: "num", "" }
                            }
                        }
                        tbody {
                            for job in sorted_jobs {
                                {
                                    let jid_log = job.id.clone();
                                    let jid_redo = job.id.clone();
                                    let jattr_log = job.attr.clone();
                                    let jattr_redo = job.attr.clone();
                                    let jactive = is_active_status(&job.status);
                                    let jtone = status_tone(&job.status);
                                    let took = fmt_took(
                                        job.started_at.as_deref(),
                                        job.finished_at.as_deref(),
                                        jactive,
                                    );
                                    let pending_pub = job
                                        .publications
                                        .iter()
                                        .find(|p| {
                                            !p.status.is_empty()
                                                && p.status != "succeeded"
                                                && p.status != "published"
                                        })
                                        .cloned();
                                    let f_l = forge.clone();
                                    let o_l = owner.clone();
                                    let n_l = name.clone();
                                    let r_l = run_id.clone();
                                    let r_redo = run_id.clone();
                                    let slot_l = log_stream.clone();
                                    let c_l = transport.clone();
                                    let c_redo = transport.clone();
                                    let err_short = job.error.as_deref().map(|e| short_error(e, 240));
                                    let pub_err_short = pending_pub
                                        .as_ref()
                                        .and_then(|p| p.last_error.as_deref())
                                        .map(|e| short_error(e, 240));
                                    rsx! {
                                        tr {
                                            td {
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
                                                if !job.artifacts.is_empty() {
                                                    div { class: "chips", style: "margin-top: 4px;",
                                                        for art in &job.artifacts {
                                                            a {
                                                                class: "chip",
                                                                href: "{art.download_url}",
                                                                download: "{art.name}",
                                                                "{art.name}"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            td { span { class: "nowrap", "{job.system}" } }
                                            td {
                                                Badge { label: job.status.clone(), tone: jtone }
                                                if job.cached {
                                                    " "
                                                    span { class: "mute", "cached" }
                                                }
                                                if let Some(pin) = &job.pin {
                                                    " "
                                                    span { class: "mute", "pin {pin}" }
                                                }
                                                if let Some(pp) = &pending_pub {
                                                    {
                                                        let pid = pp.id.clone();
                                                        let c_pub = transport.clone();
                                                        let r_pub = run_id.clone();
                                                        let attempts_sfx = if pp.attempts > 0 {
                                                            format!(" (#{})", pp.attempts)
                                                        } else {
                                                            String::new()
                                                        };
                                                        rsx! {
                                                            " "
                                                            span { class: "mute", "publish {pp.status}{attempts_sfx}" }
                                                            if is_admin && pp.status == "failed" {
                                                                " "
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
                                                        }
                                                    }
                                                }
                                            }
                                            td { class: "num", "{took}" }
                                            td { class: "num",
                                                span { class: "actions",
                                                    a {
                                                        href: "#",
                                                        onclick: move |e| {
                                                            e.prevent_default();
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
                                                            if jactive {
                                                                open_log_stream(store, &slot_l, "job", id);
                                                            } else {
                                                                close_log_stream(store, &slot_l);
                                                                let client = c_l.clone();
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
                                                        button {
                                                            r#type: "button",
                                                            class: "ghost small",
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
                                                                            store.set(st);
                                                                            on_flash.call(Flash::success(format!("{attr}: restart sent")));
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
            }
        }
    }
}

#[component]
pub fn LogView(
    store: Signal<CastStore>,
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
    let current = store.read().clone();
    let run_num = current
        .active_run
        .data()
        .filter(|d| d.run.id == run_id)
        .and_then(|d| d.run.number);
    let label = run_label(run_num, &run_id);
    let tabs = repo_band_tabs(is_admin, RepoTab::Builds, None, false);
    let full_name = format!("{owner}/{name}");

    let streaming = current.log_streaming;
    let display_text = if current.log_buffer.is_empty() && !streaming {
        "no log for this attribute (yet)".to_owned()
    } else {
        current.log_buffer.clone()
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
    let full_t = full_name.clone();
    let c_t = transport.clone();
    let slot_t = log_stream.clone();

    let stream_target = if is_eval {
        Some(run_id.clone())
    } else {
        job_id.clone()
    };
    let slot_follow = log_stream.clone();
    let text_copy = display_text.clone();
    let text_save = display_text.clone();
    let save_filename = format!("{attr}.log");

    rsx! {
        PageBand {
            title: attr.clone(),
            icon: "attrs".to_owned(),
            small: Some("last 2000 lines".to_owned()),
            crumbs: vec![
                ("home".to_owned(), "Repositories".to_owned()),
                ("owner".to_owned(), owner.clone()),
                ("repo".to_owned(), name.clone()),
                ("build".to_owned(), label.clone()),
            ],
            tabs,
            on_crumb: move |tgt: String| {
                close_log_stream(store, &slot_c);
                if tgt == "home" {
                    route.set(RepoRoute::Home);
                } else if tgt == "owner" {
                    route.set(RepoRoute::Owner {
                        forge: f_c.clone(),
                        owner: o_c.clone(),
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
                    let client = c_t.clone();
                    let full = full_t.clone();
                    route.set(RepoRoute::Repo {
                        forge: f_t.clone(),
                        owner: o_t.clone(),
                        name: n_t.clone(),
                        tab: RepoTab::Rules,
                    });
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_repo_rules(&client, &full).await;
                        store.set(st);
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
                a {
                    href: "#",
                    onclick: move |e| {
                        e.prevent_default();
                        close_log_stream(store, &slot_b);
                        route.set(RepoRoute::Build {
                            forge: f_b.clone(),
                            owner: o_b.clone(),
                            name: n_b.clone(),
                            run_id: r_b.clone(),
                        });
                    },
                    "back to build {label}"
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
                        copy_to_clipboard(&text_copy);
                        on_flash.call(Flash::info("log copied to clipboard"));
                    },
                    "Copy"
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        download_text_file(&save_filename, &text_save);
                    },
                    "Save"
                }
            },
        }
        pre { id: "build-log", class: "log", "{display_text}" }
    }
}

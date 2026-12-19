//! Full Ticket Detail Drawer: Markdown preview/edit, metadata, watchers, attachments, custom fields, worklogs, comments+reactions, activity, clone & move-project.

use crate::{
    protocol::{CycleWithMetrics, MilestoneWithMetrics, Project, ProjectDetail, TicketDetail},
    web::markdown::MarkdownView,
};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::web::BrowserTransport;
use halo_protocol::Flash;
use serde_json::{Value, json};

#[component]
pub fn TicketDrawer(
    transport: BrowserTransport,
    detail: TicketDetail,
    project_detail: Option<ProjectDetail>,
    all_projects: Vec<Project>,
    cycles: Vec<CycleWithMetrics>,
    milestones: Vec<MilestoneWithMetrics>,
    user: String,
    on_close: EventHandler<()>,
    on_open_key: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let t = detail.ticket.clone();
    let tkey = t.key_text.clone();
    let states = project_detail
        .as_ref()
        .map(|d| d.states.clone())
        .unwrap_or_default();
    let project_fields = project_detail
        .as_ref()
        .map(|d| d.fields.clone())
        .unwrap_or_default();
    let project_components = project_detail
        .as_ref()
        .map(|d| d.components.clone())
        .unwrap_or_default();

    let mut edit_mode = use_signal(|| false);
    let mut edit_title = use_signal(|| t.title.clone());
    let mut edit_desc = use_signal(|| t.description_md.clone());
    let mut edit_assignee = use_signal(|| t.assignee.clone().unwrap_or_default());
    let mut edit_labels = use_signal(|| {
        t.labels
            .iter()
            .map(|l| l.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    });
    let mut edit_pts = use_signal(|| t.estimate_points.map(|p| p.to_string()).unwrap_or_default());
    let mut edit_start = use_signal(|| t.start_date.clone().unwrap_or_default());
    let mut edit_due = use_signal(|| t.due_at.clone().unwrap_or_default());
    let mut edit_res = use_signal(|| t.resolution.clone().unwrap_or_default());
    let mut edit_orig_mins = use_signal(|| {
        t.original_estimate_minutes
            .map(|m| m.to_string())
            .unwrap_or_default()
    });
    let mut edit_parent = use_signal(String::new);
    let mut move_proj_target = use_signal(String::new);

    let mut new_check = use_signal(String::new);
    let mut new_subtask = use_signal(String::new);
    let mut new_link_target = use_signal(String::new);
    let mut new_link_kind = use_signal(|| "blocks".to_owned());
    let mut new_comment = use_signal(String::new);
    let mut editing_comment_id = use_signal(|| Option::<String>::None);
    let mut editing_comment_body = use_signal(String::new);
    let mut wl_mins = use_signal(|| "30".to_owned());
    let mut wl_note = use_signal(String::new);
    let mut footer_tab = use_signal(|| "comments".to_owned());

    let is_watching = detail.watchers.iter().any(|w| w == &user);

    let slug_branch: String = t
        .title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .take(5)
        .collect::<Vec<_>>()
        .join("-");
    let actor_prefix = if user.is_empty() {
        "dev"
    } else {
        user.as_str()
    };
    let git_cmd = format!(
        "git checkout -b {actor_prefix}/{}-{slug_branch}",
        t.key_text.to_ascii_lowercase()
    );

    let logged = detail.logged_minutes_total;
    let orig = t.original_estimate_minutes.unwrap_or(0);
    let time_pct = if orig > 0 {
        ((logged * 100) / orig).min(100)
    } else {
        0
    };

    rsx! {
        div {
            class: "desk-drawer-backdrop",
            onclick: move |_| on_close.call(()),
            div {
                class: "desk-drawer",
                onclick: move |e| e.stop_propagation(),
                // Header actions bar
                div { class: "tb",
                    span { class: "desk-card-key", "{t.key_text}" }
                    span { class: "chip", "{t.kind}" }
                    span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" }
                    if t.security_level == "restricted" {
                        span { class: "pill warn", "RESTRICTED" }
                    }
                    button {
                        class: if is_watching { "fpill on" } else { "fpill" },
                        onclick: {
                            let tr = transport.clone();
                            let k = tkey.clone();
                            move |_| {
                                let tr = tr.clone();
                                let k = k.clone();
                                spawn(async move {
                                    let res = if is_watching {
                                        tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/watchers/@me"), None).await
                                    } else {
                                        tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/watchers"), Some(json!({}))).await
                                    };
                                    match res {
                                        Ok(_) => on_refresh.call(()),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        if is_watching { "Watching ({detail.watchers.len()})" } else { "Watch ({detail.watchers.len()})" }
                    }
                    button {
                        class: "btn ghost sm",
                        onclick: {
                            let tr = transport.clone();
                            let k = tkey.clone();
                            move |_| {
                                let tr = tr.clone();
                                let k = k.clone();
                                spawn(async move {
                                    match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/clone"), Some(json!({ "include_checklist": true, "include_labels": true }))).await {
                                        Ok(v) => {
                                            let ck = v["key_text"].as_str().unwrap_or("").to_owned();
                                            on_refresh.call(());
                                            on_flash.call(Flash::success(format!("Cloned to {ck}")));
                                            if !ck.is_empty() { on_open_key.call(ck); }
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        "Clone"
                    }
                    button {
                        class: "btn ghost sm",
                        style: "margin-left: auto;",
                        onclick: move |_| on_close.call(()),
                        "Close (Esc)"
                    }
                }

                div { class: "desk-drawer-grid",
                    // Main content column
                    div { class: "fields",
                        div { class: "tb",
                            h3 { style: "margin: 0;", "{t.title}" }
                            button {
                                class: "btn ghost sm",
                                style: "margin-left: auto;",
                                onclick: move |_| edit_mode.set(!edit_mode()),
                                if edit_mode() { "Preview" } else { "Edit Description" }
                            }
                        }

                        if edit_mode() {
                            input { value: "{edit_title}", oninput: move |e| edit_title.set(e.value()) }
                            textarea {
                                rows: 7,
                                value: "{edit_desc}",
                                placeholder: "Markdown description...",
                                oninput: move |e| edit_desc.set(e.value()),
                            }
                            button {
                                class: "btn primary sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let k = k.clone();
                                        let nt = edit_title();
                                        let nd = edit_desc();
                                        spawn(async move {
                                            match tr.request_json(
                                                "PATCH",
                                                &format!("/bff/v1/desk/tickets/{k}"),
                                                Some(json!({ "title": nt, "description_md": nd })),
                                            ).await {
                                                Ok(_) => {
                                                    edit_mode.set(false);
                                                    on_refresh.call(());
                                                    on_flash.call(Flash::success("Saved changes"));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                                "Save"
                            }
                        } else {
                            div { class: "card",
                                MarkdownView { text: t.description_md.clone() }
                            }
                        }

                        // Acceptance Checklist
                        h4 { "Acceptance Checklist" }
                        for item in detail.checklist {
                            {
                                let iid = item.id.clone();
                                let iid_del = item.id.clone();
                                let k = tkey.clone();
                                let k_del = tkey.clone();
                                let next_done = item.done == 0;
                                let tr1 = transport.clone();
                                let tr2 = transport.clone();
                                rsx! {
                                    div { class: "desk-check-row",
                                        input {
                                            r#type: "checkbox",
                                            checked: item.done != 0,
                                            onchange: move |_| {
                                                let tr = tr1.clone();
                                                let k = k.clone();
                                                let iid = iid.clone();
                                                spawn(async move {
                                                    let _ = tr.request_json(
                                                        "PATCH",
                                                        &format!("/bff/v1/desk/tickets/{k}/checklist/{iid}"),
                                                        Some(json!({ "done": next_done })),
                                                    ).await;
                                                    on_refresh.call(());
                                                });
                                            },
                                        }
                                        span { class: if item.done != 0 { "desk-check-done" } else { "" }, style: "flex: 1;", "{item.text}" }
                                        button {
                                            class: "btn ghost sm",
                                            onclick: move |_| {
                                                let tr = tr2.clone();
                                                let k = k_del.clone();
                                                let iid = iid_del.clone();
                                                spawn(async move {
                                                    let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/checklist/{iid}"), None).await;
                                                    on_refresh.call(());
                                                });
                                            },
                                            "×"
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "tb",
                            input {
                                placeholder: "Add checklist item...",
                                value: "{new_check}",
                                oninput: move |e| new_check.set(e.value()),
                            }
                            button {
                                class: "btn ghost sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let k = k.clone();
                                        let txt = new_check();
                                        if txt.trim().is_empty() { return; }
                                        spawn(async move {
                                            let _ = tr.request_json(
                                                "POST",
                                                &format!("/bff/v1/desk/tickets/{k}/checklist"),
                                                Some(json!({ "text": txt })),
                                            ).await;
                                            new_check.set(String::new());
                                            on_refresh.call(());
                                        });
                                    }
                                },
                                "Add"
                            }
                        }

                        // Subtasks + inline creation
                        h4 { "Subtasks ({detail.subtasks.len()})" }
                        for sub in detail.subtasks {
                            {
                                let sk = sub.key_text.clone();
                                rsx! {
                                    div { class: "tb",
                                        button { class: "btn ghost sm", onclick: move |_| on_open_key.call(sk.clone()), "{sub.key_text}" }
                                        span { "{sub.title}" }
                                        span { class: "chip", "{sub.state_name}" }
                                    }
                                }
                            }
                        }
                        div { class: "tb",
                            input {
                                placeholder: "Add subtask title...",
                                value: "{new_subtask}",
                                oninput: move |e| new_subtask.set(e.value()),
                            }
                            button {
                                class: "btn ghost sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let proj = t.project_key.clone();
                                    let parent_k = tkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let proj = proj.clone();
                                        let parent_k = parent_k.clone();
                                        let st_title = new_subtask();
                                        if st_title.trim().is_empty() { return; }
                                        spawn(async move {
                                            match tr.request_json(
                                                "POST",
                                                "/bff/v1/desk/tickets",
                                                Some(json!({ "project": proj, "title": st_title, "parent": parent_k, "kind": "task" })),
                                            ).await {
                                                Ok(_) => {
                                                    new_subtask.set(String::new());
                                                    on_refresh.call(());
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                                "+ Subtask"
                            }
                        }

                        // Attachments
                        h4 { "Attachments ({detail.attachments.len()})" }
                        for att in detail.attachments {
                            {
                                let att_url = format!("/bff/v1/desk/tickets/{}/attachments/{}", t.key_text, att.id);
                                let is_img = att.content_type.starts_with("image/");
                                let aid = att.id.clone();
                                let k = tkey.clone();
                                let tr = transport.clone();
                                rsx! {
                                    div { class: "card",
                                        div { class: "tb",
                                            a { href: "{att_url}", target: "_blank", "{att.filename}" }
                                            span { class: "mute", "{att.size_bytes} B · {att.storage_backend}" }
                                            button {
                                                class: "btn ghost sm",
                                                style: "margin-left: auto;",
                                                onclick: move |_| {
                                                    let tr = tr.clone();
                                                    let k = k.clone();
                                                    let aid = aid.clone();
                                                    spawn(async move {
                                                        let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/attachments/{aid}"), None).await;
                                                        on_refresh.call(());
                                                    });
                                                },
                                                "Delete"
                                            }
                                        }
                                        if is_img {
                                            img { src: "{att_url}", style: "max-width: 100%; max-height: 220px; border-radius: 6px; margin-top: 6px;" }
                                        }
                                    }
                                }
                            }
                        }
                        input {
                            r#type: "file",
                            onchange: {
                                let tr = transport.clone();
                                let k = tkey.clone();
                                move |ev| {
                                    let tr = tr.clone();
                                    let k = k.clone();
                                    spawn(async move {
                                        let files = ev.files();
                                        if let Some(file) = files.into_iter().next() {
                                            let fname = file.name();
                                            if let Ok(bytes) = file.read_bytes().await {
                                                match tr.upload_multipart(
                                                    &format!("/bff/v1/desk/tickets/{k}/attachments"),
                                                    vec![],
                                                    "file",
                                                    &fname,
                                                    bytes.to_vec(),
                                                ).await {
                                                    Ok(_) => {
                                                        on_refresh.call(());
                                                        on_flash.call(Flash::success(format!("Uploaded {fname}")));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            }
                                        }
                                    });
                                }
                            },
                        }

                        // Linked Issues
                        h4 { "Linked Issues" }
                        for lk in detail.links {
                            {
                                let pk = lk.peer_key.clone();
                                let lid = lk.id.clone();
                                let k = tkey.clone();
                                let tr = transport.clone();
                                rsx! {
                                    div { class: "tb",
                                        span { class: "chip", "{lk.kind}" }
                                        button { class: "btn ghost sm", onclick: move |_| on_open_key.call(pk.clone()), "{lk.peer_key}" }
                                        span { style: "flex: 1;", "{lk.peer_title}" }
                                        button {
                                            class: "btn ghost sm",
                                            onclick: move |_| {
                                                let tr = tr.clone();
                                                let k = k.clone();
                                                let lid = lid.clone();
                                                spawn(async move {
                                                    let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/links/{lid}"), None).await;
                                                    on_refresh.call(());
                                                });
                                            },
                                            "×"
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "tb",
                            select {
                                value: "{new_link_kind}",
                                onchange: move |e| new_link_kind.set(e.value()),
                                option { value: "blocks", "blocks" }
                                option { value: "relates_to", "relates_to" }
                                option { value: "duplicates", "duplicates" }
                            }
                            input {
                                placeholder: "Target key (e.g. HIVE-4)",
                                value: "{new_link_target}",
                                oninput: move |e| new_link_target.set(e.value()),
                            }
                            button {
                                class: "btn ghost sm",
                                onclick: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |_| {
                                        let tr = tr.clone();
                                        let k = k.clone();
                                        let tgt = new_link_target();
                                        let kind = new_link_kind();
                                        if tgt.trim().is_empty() { return; }
                                        spawn(async move {
                                            match tr.request_json(
                                                "POST",
                                                &format!("/bff/v1/desk/tickets/{k}/links"),
                                                Some(json!({ "target": tgt, "kind": kind })),
                                            ).await {
                                                Ok(_) => {
                                                    new_link_target.set(String::new());
                                                    on_refresh.call(());
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    }
                                },
                                "Link"
                            }
                        }

                        // Tabbed Footer: Comments | Worklogs | Activity
                        div { class: "tb", style: "margin-top: 8px;",
                            for (tid, lbl) in [
                                ("comments", format!("Comments ({})", detail.comments.len())),
                                ("worklogs", format!("Worklogs ({logged}m)")),
                                ("activity", format!("Activity ({})", detail.activity.len())),
                            ] {
                                button {
                                    class: if footer_tab() == tid { "fpill on" } else { "fpill" },
                                    onclick: move |_| footer_tab.set(tid.to_owned()),
                                    "{lbl}"
                                }
                            }
                        }

                        if footer_tab() == "worklogs" {
                            if orig > 0 {
                                div { class: "desk-progress-row",
                                    div { class: "bar", style: "flex: 1;", i { style: "width: {time_pct}%;" } }
                                    span { "{logged}m logged / {orig}m est ({t.remaining_estimate_minutes.unwrap_or(0)}m rem)" }
                                }
                            }
                            for wl in detail.worklogs {
                                {
                                    let wid = wl.id.clone();
                                    let k = tkey.clone();
                                    let tr = transport.clone();
                                    rsx! {
                                        div { class: "tb",
                                            b { "{wl.author}" }
                                            span { class: "chip", "{wl.minutes}m" }
                                            span { style: "flex: 1;", "{wl.note}" }
                                            span { class: "mute", "{wl.logged_at}" }
                                            button {
                                                class: "btn ghost sm",
                                                onclick: move |_| {
                                                    let tr = tr.clone();
                                                    let k = k.clone();
                                                    let wid = wid.clone();
                                                    spawn(async move {
                                                        let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/worklogs/{wid}"), None).await;
                                                        on_refresh.call(());
                                                    });
                                                },
                                                "×"
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "tb",
                                input { style: "width: 80px;", placeholder: "Minutes", value: "{wl_mins}", oninput: move |e| wl_mins.set(e.value()) }
                                input { placeholder: "Worklog note...", value: "{wl_note}", oninput: move |e| wl_note.set(e.value()) }
                                button {
                                    class: "btn primary sm",
                                    onclick: {
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let k = k.clone();
                                            let mins: i64 = wl_mins().trim().parse().unwrap_or(0);
                                            let note = wl_note();
                                            if mins <= 0 { return; }
                                            spawn(async move {
                                                match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/worklogs"), Some(json!({ "minutes": mins, "note": note }))).await {
                                                    Ok(_) => {
                                                        wl_note.set(String::new());
                                                        on_refresh.call(());
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Log Time"
                                }
                            }
                        } else if footer_tab() == "activity" {
                            for act in detail.activity {
                                div { class: "tb",
                                    b { "{act.actor}" }
                                    span { class: "chip", "{act.action}" }
                                    span { class: "mute", "{act.detail_json}" }
                                    span { class: "mute", style: "margin-left: auto;", "{act.created_at}" }
                                }
                            }
                        } else {
                            for cm in detail.comments {
                                {
                                    let cid = cm.id.clone();
                                    let cid_ed = cm.id.clone();
                                    let cid_save = cm.id.clone();
                                    let cid_del = cm.id.clone();
                                    let body_ed = cm.body_md.clone();
                                    let is_editing = editing_comment_id().as_deref() == Some(cm.id.as_str());
                                    let tr_save = transport.clone();
                                    let tr_del = transport.clone();
                                    let k_save = tkey.clone();
                                    let k_del = tkey.clone();
                                    rsx! {
                                        div { class: "card",
                                            div { class: "desk-card-top",
                                                b { "{cm.author}" }
                                                if cm.edited != 0 { span { class: "mute", "(edited)" } }
                                                span { class: "mute", "{cm.created_at}" }
                                                button {
                                                    class: "btn ghost sm",
                                                    onclick: move |_| {
                                                        editing_comment_id.set(Some(cid_ed.clone()));
                                                        editing_comment_body.set(body_ed.clone());
                                                    },
                                                    "Edit"
                                                }
                                                button {
                                                    class: "btn ghost sm",
                                                    onclick: move |_| {
                                                        let tr = tr_del.clone();
                                                        let k = k_del.clone();
                                                        let cid = cid_del.clone();
                                                        spawn(async move {
                                                            let _ = tr.request_json("DELETE", &format!("/bff/v1/desk/tickets/{k}/comments/{cid}"), None).await;
                                                            on_refresh.call(());
                                                        });
                                                    },
                                                    "×"
                                                }
                                            }
                                            if is_editing {
                                                textarea {
                                                    rows: 3,
                                                    value: "{editing_comment_body}",
                                                    oninput: move |e| editing_comment_body.set(e.value()),
                                                }
                                                div { class: "tb",
                                                    button {
                                                        class: "btn primary sm",
                                                        onclick: move |_| {
                                                            let tr = tr_save.clone();
                                                            let k = k_save.clone();
                                                            let cid = cid_save.clone();
                                                            let b = editing_comment_body();
                                                            spawn(async move {
                                                                let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}/comments/{cid}"), Some(json!({ "body_md": b }))).await;
                                                                editing_comment_id.set(None);
                                                                on_refresh.call(());
                                                            });
                                                        },
                                                        "Save"
                                                    }
                                                    button { class: "btn ghost sm", onclick: move |_| editing_comment_id.set(None), "Cancel" }
                                                }
                                            } else {
                                                MarkdownView { text: cm.body_md.clone() }
                                            }
                                            div { class: "tb",
                                                for emo in ["👍", "🚀", "👀", "❤️"] {
                                                    {
                                                        let count = cm.reactions.iter().find(|r| r.emoji == emo).map(|r| r.count).unwrap_or(0);
                                                        let tr_r = transport.clone();
                                                        let k_r = tkey.clone();
                                                        let cid_r = cid.clone();
                                                        rsx! {
                                                            button {
                                                                class: if count > 0 { "fpill on" } else { "fpill" },
                                                                onclick: move |_| {
                                                                    let tr = tr_r.clone();
                                                                    let k = k_r.clone();
                                                                    let cid = cid_r.clone();
                                                                    spawn(async move {
                                                                        let _ = tr.request_json(
                                                                            "POST",
                                                                            &format!("/bff/v1/desk/tickets/{k}/comments/{cid}/reactions"),
                                                                            Some(json!({ "emoji": emo })),
                                                                        ).await;
                                                                        on_refresh.call(());
                                                                    });
                                                                },
                                                                if count > 0 { "{emo} {count}" } else { "{emo}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "tb",
                                input {
                                    placeholder: "Add a comment (@mention & Markdown supported)...",
                                    value: "{new_comment}",
                                    oninput: move |e| new_comment.set(e.value()),
                                }
                                button {
                                    class: "btn primary sm",
                                    onclick: {
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let k = k.clone();
                                            let body_md = new_comment();
                                            if body_md.trim().is_empty() { return; }
                                            spawn(async move {
                                                match tr.request_json(
                                                    "POST",
                                                    &format!("/bff/v1/desk/tickets/{k}/comments"),
                                                    Some(json!({ "body_md": body_md })),
                                                ).await {
                                                    Ok(_) => {
                                                        new_comment.set(String::new());
                                                        on_refresh.call(());
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Comment"
                                }
                            }
                        }
                    }

                    // Right metadata, Custom Fields, Move Project, & Development sidebar
                    div { class: "fields",
                        label { "Workflow State" }
                        select {
                            value: "{t.state_slug}",
                            onchange: {
                                let tr = transport.clone();
                                let k = tkey.clone();
                                move |e| {
                                    let tr = tr.clone();
                                    let k = k.clone();
                                    let val = e.value();
                                    let res = edit_res();
                                    spawn(async move {
                                        let mut body = serde_json::Map::new();
                                        body.insert("state".into(), json!(val));
                                        if !res.trim().is_empty() {
                                            body.insert("resolution".into(), json!(res));
                                        }
                                        match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/move"), Some(Value::Object(body))).await {
                                            Ok(_) => on_refresh.call(()),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                }
                            },
                            for s in states {
                                option { value: "{s.slug}", "{s.name}" }
                            }
                        }

                        label { "Priority & Kind" }
                        div { class: "tb",
                            select {
                                value: "{t.priority}",
                                onchange: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |e| {
                                        let tr = tr.clone();
                                        let k = k.clone();
                                        let val = e.value();
                                        spawn(async move {
                                            let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "priority": val }))).await;
                                            on_refresh.call(());
                                        });
                                    }
                                },
                                for p in ["urgent", "high", "medium", "low", "none"] {
                                    option { value: "{p}", "{p}" }
                                }
                            }
                            select {
                                value: "{t.kind}",
                                onchange: {
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    move |e| {
                                        let tr = tr.clone();
                                        let k = k.clone();
                                        let val = e.value();
                                        spawn(async move {
                                            let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "kind": val }))).await;
                                            on_refresh.call(());
                                        });
                                    }
                                },
                                for kd in ["task", "bug", "story", "epic", "chore", "incident"] {
                                    option { value: "{kd}", "{kd}" }
                                }
                            }
                        }

                        label { "Assignee" }
                        input { placeholder: "username", value: "{edit_assignee}", oninput: move |e| edit_assignee.set(e.value()) }
                        label { "Resolution" }
                        input { placeholder: "fixed / wont_fix / duplicate", value: "{edit_res}", oninput: move |e| edit_res.set(e.value()) }
                        label { "Labels (comma separated)" }
                        input { value: "{edit_labels}", oninput: move |e| edit_labels.set(e.value()) }
                        label { "Estimate Pts / Orig Mins" }
                        div { class: "tb",
                            input { style: "width: 72px;", placeholder: "pts", value: "{edit_pts}", oninput: move |e| edit_pts.set(e.value()) }
                            input { style: "width: 82px;", placeholder: "mins", value: "{edit_orig_mins}", oninput: move |e| edit_orig_mins.set(e.value()) }
                        }
                        label { "Start / Due Date (YYYY-MM-DD)" }
                        input { placeholder: "Start date", value: "{edit_start}", oninput: move |e| edit_start.set(e.value()) }
                        input { placeholder: "Due date", value: "{edit_due}", oninput: move |e| edit_due.set(e.value()) }
                        label { "Parent Ticket Key" }
                        input { placeholder: "e.g. HIVE-1", value: "{edit_parent}", oninput: move |e| edit_parent.set(e.value()) }

                        button {
                            class: "btn primary sm",
                            onclick: {
                                let tr = transport.clone();
                                let k = tkey.clone();
                                move |_| {
                                    let tr = tr.clone();
                                    let k = k.clone();
                                    let a = edit_assignee();
                                    let r = edit_res();
                                    let pts: Option<f64> = edit_pts().trim().parse().ok();
                                    let mins: Option<i64> = edit_orig_mins().trim().parse().ok();
                                    let sd = edit_start();
                                    let dd = edit_due();
                                    let par = edit_parent();
                                    let lbls: Vec<String> = edit_labels()
                                        .split(',')
                                        .map(|s| s.trim().to_owned())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    spawn(async move {
                                        let mut patch = serde_json::Map::new();
                                        patch.insert("assignee".into(), if a.trim().is_empty() { Value::Null } else { json!(a.trim()) });
                                        patch.insert("resolution".into(), if r.trim().is_empty() { Value::Null } else { json!(r.trim()) });
                                        patch.insert("estimate_points".into(), json!(pts));
                                        patch.insert("original_estimate_minutes".into(), json!(mins));
                                        patch.insert("start_date".into(), if sd.trim().is_empty() { Value::Null } else { json!(sd.trim()) });
                                        patch.insert("due_at".into(), if dd.trim().is_empty() { Value::Null } else { json!(dd.trim()) });
                                        patch.insert("labels".into(), json!(lbls));
                                        if !par.trim().is_empty() {
                                            patch.insert("parent".into(), json!(par.trim()));
                                        }
                                        match tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(Value::Object(patch))).await {
                                            Ok(_) => {
                                                on_refresh.call(());
                                                on_flash.call(Flash::success("Updated ticket fields"));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                    });
                                }
                            },
                            "Save Fields"
                        }

                        // Cycle & Milestone
                        label { "Cycle" }
                        select {
                            value: "{t.cycle_id.clone().unwrap_or_default()}",
                            onchange: {
                                let tr = transport.clone();
                                let k = tkey.clone();
                                move |e| {
                                    let tr = tr.clone();
                                    let k = k.clone();
                                    let val = e.value();
                                    spawn(async move {
                                        let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "cycle_id": if val.is_empty() { Value::Null } else { json!(val) } }))).await;
                                        on_refresh.call(());
                                    });
                                }
                            },
                            option { value: "", "(Backlog)" }
                            for c in cycles {
                                option { value: "{c.cycle.id}", "#{c.cycle.number} {c.cycle.name}" }
                            }
                        }
                        label { "Milestone" }
                        select {
                            value: "{t.milestone_id.clone().unwrap_or_default()}",
                            onchange: {
                                let tr = transport.clone();
                                let k = tkey.clone();
                                move |e| {
                                    let tr = tr.clone();
                                    let k = k.clone();
                                    let val = e.value();
                                    spawn(async move {
                                        let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "milestone_id": if val.is_empty() { Value::Null } else { json!(val) } }))).await;
                                        on_refresh.call(());
                                    });
                                }
                            },
                            option { value: "", "(None)" }
                            for m in milestones {
                                option { value: "{m.milestone.id}", "{m.milestone.name}" }
                            }
                        }

                        // Components
                        if !project_components.is_empty() {
                            label { "Components" }
                            div { class: "tb",
                                for comp in project_components {
                                    {
                                        let has = t.components.iter().any(|c| c.id == comp.id);
                                        let cur_names: Vec<String> = t.components.iter().map(|c| c.name.clone()).collect();
                                        let cname = comp.name.clone();
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        rsx! {
                                            button {
                                                class: if has { "fpill on" } else { "fpill" },
                                                onclick: move |_| {
                                                    let tr = tr.clone();
                                                    let k = k.clone();
                                                    let mut next = cur_names.clone();
                                                    if has {
                                                        next.retain(|n| n != &cname);
                                                    } else {
                                                        next.push(cname.clone());
                                                    }
                                                    spawn(async move {
                                                        let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "components": next }))).await;
                                                        on_refresh.call(());
                                                    });
                                                },
                                                "{comp.name}"
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Custom Fields
                        if !project_fields.is_empty() {
                            h4 { "Custom Fields" }
                            for cf in project_fields {
                                {
                                    let cur_val = detail
                                        .custom_fields
                                        .iter()
                                        .find(|v| v.field_id == cf.id)
                                        .map(|v| match &v.value {
                                            Value::String(s) => s.clone(),
                                            other => other.to_string(),
                                        })
                                        .unwrap_or_default();
                                    let opts: Vec<String> = serde_json::from_str(&cf.options_json).unwrap_or_default();
                                    let slug = cf.slug.clone();
                                    let ft = cf.field_type.clone();
                                    let tr = transport.clone();
                                    let k = tkey.clone();
                                    rsx! {
                                        label { "{cf.name}" }
                                        if cf.field_type == "select" && !opts.is_empty() {
                                            select {
                                                value: "{cur_val}",
                                                onchange: move |e| {
                                                    let tr = tr.clone();
                                                    let k = k.clone();
                                                    let slug = slug.clone();
                                                    let val = e.value();
                                                    spawn(async move {
                                                        let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "custom_fields": { slug: val } }))).await;
                                                        on_refresh.call(());
                                                    });
                                                },
                                                option { value: "", "(unset)" }
                                                for o in opts {
                                                    option { value: "{o}", "{o}" }
                                                }
                                            }
                                        } else {
                                            input {
                                                value: "{cur_val}",
                                                placeholder: "{cf.field_type}",
                                                onchange: move |e| {
                                                    let tr = tr.clone();
                                                    let k = k.clone();
                                                    let slug = slug.clone();
                                                    let raw = e.value();
                                                    let parsed = if ft == "number" {
                                                        raw.parse::<f64>().map(Value::from).unwrap_or(Value::String(raw))
                                                    } else if ft == "bool" {
                                                        Value::Bool(raw == "true")
                                                    } else {
                                                        Value::String(raw)
                                                    };
                                                    spawn(async move {
                                                        let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "custom_fields": { slug: parsed } }))).await;
                                                        on_refresh.call(());
                                                    });
                                                },
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Security level & Cross-project move
                        label { "Security Level" }
                        select {
                            value: "{t.security_level}",
                            onchange: {
                                let tr = transport.clone();
                                let k = tkey.clone();
                                move |e| {
                                    let tr = tr.clone();
                                    let k = k.clone();
                                    let val = e.value();
                                    spawn(async move {
                                        let _ = tr.request_json("PATCH", &format!("/bff/v1/desk/tickets/{k}"), Some(json!({ "security_level": val }))).await;
                                        on_refresh.call(());
                                    });
                                }
                            },
                            option { value: "default", "Default (Project Members)" }
                            option { value: "restricted", "Restricted (ACL Only)" }
                        }

                        if all_projects.len() > 1 {
                            label { "Move to Project" }
                            div { class: "tb",
                                select {
                                    value: "{move_proj_target}",
                                    onchange: move |e| move_proj_target.set(e.value()),
                                    option { value: "", "Select project..." }
                                    for p in all_projects {
                                        if p.key != t.project_key {
                                            option { value: "{p.key}", "{p.key}" }
                                        }
                                    }
                                }
                                button {
                                    class: "btn ghost sm",
                                    onclick: {
                                        let tr = transport.clone();
                                        let k = tkey.clone();
                                        move |_| {
                                            let tr = tr.clone();
                                            let k = k.clone();
                                            let tgt = move_proj_target();
                                            if tgt.is_empty() { return; }
                                            spawn(async move {
                                                match tr.request_json("POST", &format!("/bff/v1/desk/tickets/{k}/move-project"), Some(json!({ "target_project": tgt }))).await {
                                                    Ok(v) => {
                                                        let nk = v["key_text"].as_str().unwrap_or("").to_owned();
                                                        on_refresh.call(());
                                                        on_flash.call(Flash::success(format!("Moved to {nk} (old key redirects)")));
                                                        if !nk.is_empty() { on_open_key.call(nk); }
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        }
                                    },
                                    "Move"
                                }
                            }
                        }

                        // Development Panel (veco / cast / bank)
                        h4 { "Development" }
                        code { style: "font-size: 11px; word-break: break-all;", "{git_cmd}" }
                        if detail.dev_links.is_empty() {
                            span { class: "mute", "No linked veco commits, patches, or cast runs yet." }
                        }
                        for dl in detail.dev_links {
                            div { class: "desk-dev-pill",
                                b { "{dl.provider}/{dl.kind}" }
                                span { "{dl.status}" }
                                if !dl.url.is_empty() {
                                    a { href: "{dl.url}", target: "_blank", "{dl.title}" }
                                } else {
                                    span { "{dl.title}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

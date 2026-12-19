//! Linear-style Kanban board with swimlanes, header quick-add, and LexoRank drag-and-drop.

use crate::protocol::{TicketSummary, WorkflowState};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{kit::Icon, web::BrowserTransport};
use halo_protocol::Flash;
use serde_json::json;
use std::collections::BTreeMap;

fn swimlane_groups(tickets: &[TicketSummary], mode: &str) -> Vec<(String, Vec<TicketSummary>)> {
    if mode == "none" {
        return vec![("All Issues".to_owned(), tickets.to_vec())];
    }
    let mut map: BTreeMap<String, Vec<TicketSummary>> = BTreeMap::new();
    for t in tickets {
        let key = match mode {
            "priority" => match t.priority.as_str() {
                "urgent" => "0: Urgent".to_owned(),
                "high" => "1: High".to_owned(),
                "medium" => "2: Medium".to_owned(),
                "low" => "3: Low".to_owned(),
                _ => "4: None".to_owned(),
            },
            "assignee" => t
                .assignee
                .clone()
                .map(|a| format!("@{a}"))
                .unwrap_or_else(|| "Unassigned".to_owned()),
            "epic" => t
                .parent_id
                .clone()
                .map(|p| {
                    tickets
                        .iter()
                        .find(|x| x.id == p)
                        .map(|e| format!("{} — {}", e.key_text, e.title))
                        .unwrap_or(p)
                })
                .unwrap_or_else(|| "No Epic".to_owned()),
            _ => "All".to_owned(),
        };
        map.entry(key).or_default().push(t.clone());
    }
    map.into_iter()
        .map(|(k, v)| {
            let label = k
                .split_once(": ")
                .map(|(_, rest)| rest.to_owned())
                .unwrap_or(k);
            (label, v)
        })
        .collect()
}

fn initials(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "?".into();
    }
    let parts: Vec<&str> = trimmed
        .split([' ', '-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        let a = parts[0].chars().next().unwrap_or('?');
        let b = parts[1].chars().next().unwrap_or('?');
        format!("{a}{b}").to_ascii_uppercase()
    } else {
        trimmed
            .chars()
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase()
    }
}

#[component]
pub fn BoardView(
    transport: BrowserTransport,
    active_project: String,
    states: Vec<WorkflowState>,
    tickets: Vec<TicketSummary>,
    mut swimlane: Signal<String>,
    on_open: EventHandler<String>,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut dragging_key = use_signal(|| Option::<String>::None);
    let mut drag_over_col = use_signal(|| Option::<String>::None);
    let mut quick_add_col = use_signal(|| Option::<String>::None);
    let mut quick_add_title = use_signal(String::new);

    let tr_move = transport.clone();
    let do_move = move |ticket_key: String, target_slug: String, before_key: Option<String>| {
        let tr = tr_move.clone();
        spawn(async move {
            let mut body = serde_json::Map::new();
            body.insert("state".into(), json!(target_slug));
            if let Some(bk) = before_key
                && bk != ticket_key
            {
                body.insert("before_ticket".into(), json!(bk));
            }
            match tr
                .request_json(
                    "POST",
                    &format!("/bff/v1/desk/tickets/{ticket_key}/move"),
                    Some(serde_json::Value::Object(body)),
                )
                .await
            {
                Ok(_) => on_refresh.call(()),
                Err(e) => on_flash.call(Flash::error(e.message)),
            }
        });
    };

    let lanes = swimlane_groups(&tickets, &swimlane());

    rsx! {
        div { class: "tb",
            span { class: "mute", style: "font-size: var(--site-font-small);", "Group by" }
            div { class: "seg",
                for (id, lbl) in [
                    ("none", "None"),
                    ("priority", "Priority"),
                    ("assignee", "Assignee"),
                    ("epic", "Epic"),
                ] {
                    button {
                        r#type: "button",
                        class: if swimlane() == id { "on" } else { "" },
                        onclick: move |_| swimlane.set(id.to_owned()),
                        "{lbl}"
                    }
                }
            }
            span { class: "mute", style: "margin-left: auto; font-size: var(--site-font-small);", "{tickets.len()} issues" }
        }

        for (lane_label, lane_tickets) in lanes {
            div { class: "desk-lane",
                if swimlane() != "none" {
                    div { class: "desk-lane-head",
                        span { "{lane_label}" }
                        span { class: "desk-col-count", "{lane_tickets.len()}" }
                    }
                }
                div { class: "desk-board",
                    for (col_idx, ws) in states.iter().enumerate() {
                        {
                            let ws_id = ws.id.clone();
                            let ws_slug = ws.slug.clone();
                            let ws_slug_over = ws.slug.clone();
                            let ws_slug_drop = ws.slug.clone();
                            let ws_slug_add = ws.slug.clone();
                            let ws_slug_submit = ws.slug.clone();
                            let prev_slug = col_idx
                                .checked_sub(1)
                                .and_then(|i| states.get(i))
                                .map(|s| s.slug.clone());
                            let next_slug = states.get(col_idx + 1).map(|s| s.slug.clone());
                            let col_tickets: Vec<TicketSummary> = lane_tickets
                                .iter()
                                .filter(|t| t.state_id == ws_id)
                                .cloned()
                                .collect();
                            let wip_over = ws.wip_limit.is_some_and(|w| col_tickets.len() as i64 > w);
                            let is_over = drag_over_col().as_deref() == Some(ws.slug.as_str());
                            let is_adding = quick_add_col().as_deref() == Some(ws.slug.as_str());
                            let mv_col = do_move.clone();
                            let mv_card = do_move.clone();
                            let tr_q = transport.clone();
                            let proj_q = active_project.clone();
                            rsx! {
                                div {
                                    class: if is_over { "desk-col drag-over" } else { "desk-col" },
                                    ondragover: move |e| {
                                        e.prevent_default();
                                        drag_over_col.set(Some(ws_slug_over.clone()));
                                    },
                                    ondragleave: move |_| drag_over_col.set(None),
                                    ondrop: move |_| {
                                        drag_over_col.set(None);
                                        let dk = dragging_key.peek().clone();
                                        if let Some(dk) = dk {
                                            dragging_key.set(None);
                                            mv_col(dk, ws_slug_drop.clone(), None);
                                        }
                                    },
                                    div { class: "desk-col-head",
                                        span { class: "desk-col-dot", style: "background: {ws.color};" }
                                        span { "{ws.name}" }
                                        span { class: if wip_over { "desk-col-count over" } else { "desk-col-count" },
                                            if let Some(wip) = ws.wip_limit {
                                                "{col_tickets.len()}/{wip}"
                                            } else {
                                                "{col_tickets.len()}"
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "iconbtn desk-col-add",
                                            title: "Add issue to {ws.name}",
                                            onclick: move |_| {
                                                if quick_add_col().as_deref() == Some(ws_slug_add.as_str()) {
                                                    quick_add_col.set(None);
                                                } else {
                                                    quick_add_col.set(Some(ws_slug_add.clone()));
                                                    quick_add_title.set(String::new());
                                                }
                                            },
                                            Icon { name: "plus".to_owned(), size: 14 }
                                        }
                                    }

                                    if is_adding {
                                        div { class: "desk-quick-form",
                                            input {
                                                placeholder: "Issue title…",
                                                value: "{quick_add_title}",
                                                oninput: move |e| quick_add_title.set(e.value()),
                                            }
                                            button {
                                                r#type: "button",
                                                class: "btn primary sm",
                                                onclick: move |_| {
                                                    let title = quick_add_title().trim().to_owned();
                                                    if title.is_empty() {
                                                        return;
                                                    }
                                                    let tr = tr_q.clone();
                                                    let proj = proj_q.clone();
                                                    let slug = ws_slug_submit.clone();
                                                    spawn(async move {
                                                        match tr
                                                            .request_json(
                                                                "POST",
                                                                "/bff/v1/desk/tickets",
                                                                Some(json!({ "project": proj, "title": title, "state": slug })),
                                                            )
                                                            .await
                                                        {
                                                            Ok(_) => {
                                                                quick_add_title.set(String::new());
                                                                quick_add_col.set(None);
                                                                on_refresh.call(());
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    });
                                                },
                                                "Add"
                                            }
                                        }
                                    }

                                    div { class: "desk-col-cards",
                                        if col_tickets.is_empty() && !is_adding {
                                            div { class: "desk-col-empty", "No issues" }
                                        }
                                        for t in col_tickets {
                                            {
                                                let key_click = t.key_text.clone();
                                                let key_drag = t.key_text.clone();
                                                let key_drop_before = t.key_text.clone();
                                                let key_left = t.key_text.clone();
                                                let key_right = t.key_text.clone();
                                                let p_slug = prev_slug.clone();
                                                let n_slug = next_slug.clone();
                                                let slug_here = ws_slug.clone();
                                                let mv_b = mv_card.clone();
                                                let mv_l = mv_card.clone();
                                                let mv_r = mv_card.clone();
                                                rsx! {
                                                    div {
                                                        class: "desk-card",
                                                        draggable: true,
                                                        ondragstart: move |_| dragging_key.set(Some(key_drag.clone())),
                                                        ondragover: move |e| e.prevent_default(),
                                                        ondrop: move |ev| {
                                                            ev.stop_propagation();
                                                            drag_over_col.set(None);
                                                            let dk = dragging_key.peek().clone();
                                                            if let Some(dk) = dk {
                                                                dragging_key.set(None);
                                                                mv_b(dk, slug_here.clone(), Some(key_drop_before.clone()));
                                                            }
                                                        },
                                                        onclick: move |_| on_open.call(key_click.clone()),
                                                        div { class: "desk-card-top",
                                                            span { class: "desk-card-key", "{t.key_text}" }
                                                            span { style: "display: inline-flex; align-items: center; gap: 6px;",
                                                                span { class: "desk-card-move",
                                                                    if let Some(ps) = p_slug {
                                                                        button {
                                                                            r#type: "button",
                                                                            class: "ghost",
                                                                            title: "Move left",
                                                                            onclick: move |ev| {
                                                                                ev.stop_propagation();
                                                                                mv_l(key_left.clone(), ps.clone(), None);
                                                                            },
                                                                            "←"
                                                                        }
                                                                    }
                                                                    if let Some(ns) = n_slug {
                                                                        button {
                                                                            r#type: "button",
                                                                            class: "ghost",
                                                                            title: "Move right",
                                                                            onclick: move |ev| {
                                                                                ev.stop_propagation();
                                                                                mv_r(key_right.clone(), ns.clone(), None);
                                                                            },
                                                                            "→"
                                                                        }
                                                                    }
                                                                }
                                                                if t.priority != "none" {
                                                                    span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" }
                                                                }
                                                            }
                                                        }
                                                        div { class: "desk-card-title", "{t.title}" }
                                                        div { class: "desk-card-foot",
                                                            div { class: "desk-card-tags",
                                                                span { class: "chip", "{t.kind}" }
                                                                for lbl in t.labels.iter().take(2) {
                                                                    span { class: "chip", style: "border-color: {lbl.color};", "{lbl.name}" }
                                                                }
                                                                if let Some(pts) = t.estimate_points {
                                                                    span { class: "chip", "{pts}pt" }
                                                                }
                                                                for dl in t.dev_links.iter().take(1) {
                                                                    {
                                                                        let tone_cls = match dl.status.as_str() {
                                                                            "succeeded" | "merged" => "desk-dev-pill desk-dev-ok",
                                                                            "failed" => "desk-dev-pill desk-dev-bad",
                                                                            _ => "desk-dev-pill desk-dev-warn",
                                                                        };
                                                                        rsx! { span { class: "{tone_cls}", "{dl.provider}:{dl.status}" } }
                                                                    }
                                                                }
                                                            }
                                                            div { class: "desk-card-right",
                                                                if t.subtask_total > 0 {
                                                                    span { "{t.subtask_done}/{t.subtask_total}" }
                                                                }
                                                                if t.comment_count > 0 {
                                                                    span { "💬 {t.comment_count}" }
                                                                }
                                                                if let Some(ref a) = t.assignee {
                                                                    span { class: "desk-avatar", title: "@{a}", "{initials(a)}" }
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

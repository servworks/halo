//! Interactive Kanban board with working swimlanes and intra-column LexoRank drag-and-drop.

use crate::protocol::{TicketSummary, WorkflowState};
use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::web::BrowserTransport;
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
                .unwrap_or_else(|| "No Epic / Standalone".to_owned()),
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
    let mut quick_add_state = use_signal(String::new);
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
            span { class: "mute", "Swimlanes:" }
            for (id, lbl) in [("none", "None"), ("priority", "Priority"), ("assignee", "Assignee"), ("epic", "Epic")] {
                button {
                    class: if swimlane() == id { "fpill on" } else { "fpill" },
                    onclick: move |_| swimlane.set(id.to_owned()),
                    "{lbl}"
                }
            }
            span { class: "mute", "{tickets.len()} tickets" }
        }
        for (lane_label, lane_tickets) in lanes {
            div { class: "desk-lane",
                if swimlane() != "none" {
                    div { class: "desk-lane-head",
                        b { "{lane_label}" }
                        span { class: "pill none", "{lane_tickets.len()}" }
                    }
                }
                div { class: "desk-board",
                    for (col_idx, ws) in states.iter().enumerate() {
                        {
                            let ws_id = ws.id.clone();
                            let ws_slug = ws.slug.clone();
                            let ws_slug_drop = ws.slug.clone();
                            let ws_slug_quick = ws.slug.clone();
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
                            let mv_col = do_move.clone();
                            let mv_card = do_move.clone();
                            let tr_q = transport.clone();
                            let proj_q = active_project.clone();
                            rsx! {
                                div {
                                    class: "desk-col",
                                    ondragover: move |e| e.prevent_default(),
                                    ondrop: move |_| {
                                        let dk = dragging_key.peek().clone();
                                        if let Some(dk) = dk {
                                            dragging_key.set(None);
                                            mv_col(dk, ws_slug_drop.clone(), None);
                                        }
                                    },
                                    div { class: "desk-col-head",
                                        span {
                                            span { class: "desk-col-dot", style: "background: {ws.color}; margin-right: 6px;" }
                                            "{ws.name}"
                                        }
                                        span { class: if wip_over { "pill fail" } else { "pill none" },
                                            if let Some(wip) = ws.wip_limit {
                                                "{col_tickets.len()}/{wip}"
                                            } else {
                                                "{col_tickets.len()}"
                                            }
                                        }
                                    }
                                    div { class: "desk-col-cards",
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
                                                            let dk = dragging_key.peek().clone();
                                                            if let Some(dk) = dk {
                                                                dragging_key.set(None);
                                                                mv_b(dk, slug_here.clone(), Some(key_drop_before.clone()));
                                                            }
                                                        },
                                                        onclick: move |_| on_open.call(key_click.clone()),
                                                        div { class: "desk-card-top",
                                                            span { class: "desk-card-key", "{t.key_text}" }
                                                            span { class: "desk-prio desk-prio-{t.priority}", "{t.priority}" }
                                                        }
                                                        div { class: "desk-card-title", "{t.title}" }
                                                        div { class: "desk-card-meta",
                                                            span { class: "chip", "{t.kind}" }
                                                            if let Some(ref a) = t.assignee {
                                                                span { class: "chip", "@{a}" }
                                                            }
                                                            if let Some(pts) = t.estimate_points {
                                                                span { class: "chip", "{pts}pt" }
                                                            }
                                                            if t.subtask_total > 0 {
                                                                span { class: "chip", "{t.subtask_done}/{t.subtask_total} sub" }
                                                            }
                                                            if t.security_level == "restricted" {
                                                                span { class: "pill warn", "LOCKED" }
                                                            }
                                                            if let Some(ref sla) = t.sla_status {
                                                                span {
                                                                    class: if sla.breached { "pill fail" } else if sla.paused { "pill none" } else { "pill ok" },
                                                                    if sla.breached {
                                                                        "SLA BREACHED"
                                                                    } else if sla.paused {
                                                                        "SLA PAUSED"
                                                                    } else if let Some(m) = sla.remaining_resolution_mins {
                                                                        "SLA {m}m"
                                                                    } else {
                                                                        "SLA OK"
                                                                    }
                                                                }
                                                            }
                                                            for c in &t.components {
                                                                span { class: "chip", "{c.name}" }
                                                            }
                                                            for lbl in &t.labels {
                                                                span { class: "chip", style: "border-color: {lbl.color};", "{lbl.name}" }
                                                            }
                                                            for dl in t.dev_links.iter().take(2) {
                                                                span {
                                                                    class: match dl.status.as_str() {
                                                                        "succeeded" | "merged" => "desk-dev-pill desk-dev-ok",
                                                                        "failed" => "desk-dev-pill desk-dev-bad",
                                                                        _ => "desk-dev-pill desk-dev-warn",
                                                                    },
                                                                    "{dl.provider}:{dl.kind}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "tb",
                                                            if let Some(ps) = p_slug {
                                                                button {
                                                                    class: "btn ghost sm",
                                                                    onclick: move |ev| {
                                                                        ev.stop_propagation();
                                                                        mv_l(key_left.clone(), ps.clone(), None);
                                                                    },
                                                                    "←"
                                                                }
                                                            }
                                                            if let Some(ns) = n_slug {
                                                                button {
                                                                    class: "btn ghost sm",
                                                                    onclick: move |ev| {
                                                                        ev.stop_propagation();
                                                                        mv_r(key_right.clone(), ns.clone(), None);
                                                                    },
                                                                    "→"
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if swimlane() == "none" {
                                        div { class: "desk-quick-add",
                                            if quick_add_state() == ws_slug {
                                                input {
                                                    placeholder: "Quick ticket title...",
                                                    value: "{quick_add_title}",
                                                    oninput: move |e| quick_add_title.set(e.value()),
                                                }
                                                button {
                                                    class: "btn primary sm",
                                                    onclick: move |_| {
                                                        let tr = tr_q.clone();
                                                        let proj = proj_q.clone();
                                                        let title = quick_add_title();
                                                        let st_slug = ws_slug_quick.clone();
                                                        if title.trim().is_empty() { return; }
                                                        spawn(async move {
                                                            match tr.request_json(
                                                                "POST",
                                                                "/bff/v1/desk/tickets",
                                                                Some(json!({ "project": proj, "title": title, "state": st_slug })),
                                                            ).await {
                                                                Ok(_) => {
                                                                    quick_add_title.set(String::new());
                                                                    quick_add_state.set(String::new());
                                                                    on_refresh.call(());
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                        });
                                                    },
                                                    "Add"
                                                }
                                            } else {
                                                button {
                                                    class: "btn ghost sm",
                                                    onclick: move |_| {
                                                        quick_add_state.set(ws_slug.clone());
                                                        quick_add_title.set(String::new());
                                                    },
                                                    "+ Quick add"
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

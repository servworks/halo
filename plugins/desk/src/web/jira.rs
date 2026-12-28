//! Reusable Jira visual primitives: issue type badges, priority icons, status lozenges, avatars, and Create Issue modal.

use crate::protocol::{
    CycleWithMetrics, MilestoneWithMetrics, Project, TicketTemplate, WorkflowState,
};
use dioxus::prelude::*;
use halo_core::{
    HaloTransport,
    format::{format_duration, parse_iso_to_epoch},
};
use halo_plugin::{
    kit::{ModalLayer, page_now_secs},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use serde_json::{Value, json};

pub fn initials(name: &str) -> String {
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

pub fn deterministic_hue(seed: &str) -> u16 {
    let mut h: u32 = 2166136261;
    for b in seed.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    const HUES: [u16; 10] = [212, 152, 268, 28, 342, 188, 240, 124, 12, 304];
    HUES[(h as usize) % HUES.len()]
}

pub fn status_category_class(category: &str) -> &'static str {
    match category {
        "completed" => "jira-st jira-st-done",
        "started" => "jira-st jira-st-progress",
        "canceled" => "jira-st jira-st-canceled",
        _ => "jira-st jira-st-todo",
    }
}

pub fn dev_link_class(status: &str) -> &'static str {
    match status.to_ascii_lowercase().as_str() {
        "succeeded" | "success" | "merged" | "passed" | "ok" => "jira-dev-pill jira-dev-ok",
        "failed" | "failure" | "error" | "closed" => "jira-dev-pill jira-dev-bad",
        "running" | "pending" | "open" | "queued" => "jira-dev-pill jira-dev-warn",
        _ => "jira-dev-pill",
    }
}

pub fn format_minutes(mins: i64) -> String {
    if mins <= 0 {
        return "0m".into();
    }
    let h = mins / 60;
    let m = mins % 60;
    match (h, m) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// Checks whether a ticket claim lease timestamp is still in the future.
pub fn is_lease_active(expires_at: Option<&str>) -> bool {
    let Some(exp) = expires_at.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let now = page_now_secs();
    match parse_iso_to_epoch(exp) {
        Some(ts) if now > 0 => ts > now,
        Some(_) => true,
        None => false,
    }
}

/// Formats remaining lease TTL relative to browser clock.
pub fn format_ttl_remaining(expires_at: Option<&str>) -> String {
    let Some(exp) = expires_at.map(str::trim).filter(|s| !s.is_empty()) else {
        return "—".into();
    };
    let now = page_now_secs();
    if let Some(ts) = parse_iso_to_epoch(exp)
        && now > 0
    {
        let diff = ts - now;
        if diff <= 0 {
            return "expired".into();
        }
        return format!("{} left", format_duration(diff as u64));
    }
    exp.get(..16).unwrap_or(exp).replace('T', " ")
}

/// Formats artifact retention state into a compact badge label and status tone.
pub fn format_artifact_expiry(
    pinned: i64,
    state: &str,
    expires_at: Option<&str>,
) -> (String, StatusTone) {
    if state == "expired" {
        return ("Expired".into(), StatusTone::Fail);
    }
    if pinned != 0 {
        return ("Pinned".into(), StatusTone::Ok);
    }
    let Some(exp) = expires_at.map(str::trim).filter(|s| !s.is_empty()) else {
        return ("Forever".into(), StatusTone::None);
    };
    let date = exp.get(..10).unwrap_or(exp);
    let now = page_now_secs();
    if let Some(ts) = parse_iso_to_epoch(exp)
        && now > 0
    {
        let diff = ts - now;
        if diff <= 0 {
            return ("Expiring".into(), StatusTone::Warn);
        }
        let tone = if diff <= 3 * 86_400 {
            StatusTone::Warn
        } else {
            StatusTone::None
        };
        return (format!("Expires {date}"), tone);
    }
    (format!("Expires {date}"), StatusTone::None)
}

pub fn check_status_tone(status: &str) -> StatusTone {
    match status {
        "pass" => StatusTone::Ok,
        "fail" => StatusTone::Fail,
        "running" => StatusTone::Warn,
        _ => StatusTone::None,
    }
}

pub fn is_image_artifact(content_type: &str, filename: &str) -> bool {
    let ct = content_type.trim().to_ascii_lowercase();
    let lower = filename.trim().to_ascii_lowercase();
    ct.starts_with("image/")
        || [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"]
            .iter()
            .any(|ext| lower.ends_with(ext))
}

pub fn is_text_previewable(content_type: &str, filename: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    let lower = filename.to_ascii_lowercase();
    ct.starts_with("text/")
        || ct.contains("json")
        || ct.contains("toml")
        || ct.contains("xml")
        || ct.contains("yaml")
        || [
            ".md",
            ".markdown",
            ".txt",
            ".log",
            ".diff",
            ".patch",
            ".toml",
            ".json",
            ".yaml",
            ".yml",
            ".csv",
        ]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub fn is_markdown_artifact(kind: &str, content_type: &str, filename: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    kind == "walkthrough"
        || content_type.to_ascii_lowercase().contains("markdown")
        || lower.ends_with(".md")
        || lower.ends_with(".markdown")
}

#[component]
pub fn IssueTypeIcon(kind: String, #[props(default = 16)] size: u32) -> Element {
    let k = kind.to_ascii_lowercase();
    let (bg, title) = match k.as_str() {
        "plan" => ("#0d9488", "Plan"),
        "epic" => ("#904ee2", "Epic"),
        "story" => ("#36b37e", "Story"),
        "bug" => ("#e5493a", "Bug"),
        "incident" => ("#ff7452", "Incident"),
        "chore" => ("#6b778c", "Chore"),
        "todo" => ("#14b8a6", "Todo"),
        "gap" => ("#f59e0b", "Gap"),
        "subtask" => ("#00b8d9", "Subtask"),
        _ => ("#4bade8", "Task"),
    };
    rsx! {
        span {
            class: "jira-type-ico",
            title: "{title}",
            style: "width: {size}px; height: {size}px; background: {bg};",
            svg {
                width: "{size}",
                height: "{size}",
                view_box: "0 0 16 16",
                fill: "none",
                "aria-hidden": "true",
                match k.as_str() {
                    "plan" => rsx! {
                        path { d: "M8 2.6L13.2 5.6L8 8.6L2.8 5.6Z", fill: "#fff" }
                        path { d: "M3.2 8.2L8 10.9L12.8 8.2", stroke: "#fff", stroke_width: "1.5", stroke_linecap: "round", stroke_linejoin: "round" }
                        path { d: "M3.2 10.7L8 13.4L12.8 10.7", stroke: "#fff", stroke_width: "1.5", stroke_linecap: "round", stroke_linejoin: "round" }
                    },
                    "epic" => rsx! {
                        path { d: "M9.3 2.5L4.5 8.7h3.2L6.7 13.5l4.8-6.2H8.3l1-4.8z", fill: "#fff" }
                    },
                    "story" => rsx! {
                        path { d: "M5 3.2h6a.8.8 0 0 1 .8.8v8.8l-3.8-2.3-3.8 2.3V4a.8.8 0 0 1 .8-.8z", fill: "#fff" }
                    },
                    "bug" => rsx! {
                        circle { cx: "8", cy: "8", r: "3.2", fill: "#fff" }
                    },
                    "incident" => rsx! {
                        path { d: "M8 3.2l4.6 8.4H3.4L8 3.2z", fill: "#fff" }
                    },
                    "chore" => rsx! {
                        path { d: "M5 5h6v6H5z", stroke: "#fff", stroke_width: "1.6", fill: "none" }
                    },
                    "todo" => rsx! {
                        rect { x: "3.2", y: "3.2", width: "9.6", height: "9.6", rx: "2", stroke: "#fff", stroke_width: "1.4", fill: "none" }
                        path { d: "M5.5 8.1l1.7 1.7 3.4-3.5", stroke: "#fff", stroke_width: "1.6", stroke_linecap: "round", stroke_linejoin: "round" }
                    },
                    "gap" => rsx! {
                        path { d: "M8 2.6L13.4 8L8 13.4L2.6 8Z", stroke: "#fff", stroke_width: "1.5", fill: "none" }
                        path { d: "M8 5.4v3.1", stroke: "#fff", stroke_width: "1.6", stroke_linecap: "round" }
                        circle { cx: "8", cy: "10.6", r: "0.9", fill: "#fff" }
                    },
                    "subtask" => rsx! {
                        rect { x: "3.5", y: "3.5", width: "4", height: "4", rx: "0.8", fill: "#fff" }
                        rect { x: "8.5", y: "8.5", width: "4", height: "4", rx: "0.8", fill: "#fff" }
                    },
                    _ => rsx! {
                        path { d: "M4.2 8.2l2.5 2.5 5.1-5.2", stroke: "#fff", stroke_width: "1.9", stroke_linecap: "round", stroke_linejoin: "round" }
                    },
                }
            }
        }
    }
}

#[component]
pub fn PriorityIcon(priority: String, #[props(default = 15)] size: u32) -> Element {
    let p = priority.to_ascii_lowercase();
    let title = match p.as_str() {
        "urgent" => "Highest / Urgent",
        "high" => "High",
        "medium" => "Medium",
        "low" => "Low",
        _ => "No priority",
    };
    rsx! {
        span {
            class: "jira-prio-ico",
            title: "{title}",
            svg {
                width: "{size}",
                height: "{size}",
                view_box: "0 0 16 16",
                fill: "none",
                "aria-hidden": "true",
                match p.as_str() {
                    "urgent" => rsx! {
                        path { d: "M3.5 8.5L8 4l4.5 4.5", stroke: "#e5493a", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round" }
                        path { d: "M3.5 12.2L8 7.7l4.5 4.5", stroke: "#e5493a", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round" }
                    },
                    "high" => rsx! {
                        path { d: "M3.5 10.2L8 5.7l4.5 4.5", stroke: "#ff5630", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round" }
                    },
                    "medium" => rsx! {
                        path { d: "M3.5 6.2h9M3.5 9.8h9", stroke: "#ffab00", stroke_width: "2", stroke_linecap: "round" }
                    },
                    "low" => rsx! {
                        path { d: "M3.5 5.8L8 10.3l4.5-4.5", stroke: "#2684ff", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round" }
                    },
                    _ => rsx! {
                        path { d: "M4 8h8", stroke: "var(--mute)", stroke_width: "1.6", stroke_linecap: "round" }
                    },
                }
            }
        }
    }
}

#[component]
pub fn StatusLozenge(name: String, category: String) -> Element {
    let cls = status_category_class(&category);
    rsx! {
        span { class: "{cls}", "{name}" }
    }
}

#[component]
pub fn StatusDropdown(
    transport: BrowserTransport,
    ticket_key: String,
    state_slug: String,
    state_category: String,
    states: Vec<WorkflowState>,
    #[props(default = false)] large: bool,
    on_refresh: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let base = status_category_class(&state_category);
    let cls = if large {
        format!("{base} jira-st-select jira-st-lg")
    } else {
        format!("{base} jira-st-select")
    };
    rsx! {
        select {
            class: "{cls}",
            aria_label: "Change status for {ticket_key}",
            value: "{state_slug}",
            onclick: move |e| e.stop_propagation(),
            onchange: {
                let tr = transport.clone();
                let k = ticket_key.clone();
                move |e| {
                    e.stop_propagation();
                    let tr = tr.clone();
                    let k = k.clone();
                    let val = e.value();
                    spawn(async move {
                        match tr
                            .request_json(
                                "POST",
                                &format!("/bff/v1/desk/tickets/{k}/move"),
                                Some(json!({ "state": val })),
                            )
                            .await
                        {
                            Ok(_) => on_refresh.call(()),
                            Err(err) => on_flash.call(Flash::error(err.message)),
                        }
                    });
                }
            },
            for s in states {
                option { value: "{s.slug}", selected: s.slug == state_slug, "{s.name}" }
            }
        }
    }
}

#[component]
pub fn ProjectAvatar(project_key: String, #[props(default = 28)] size: u32) -> Element {
    let hue = deterministic_hue(&project_key);
    let txt: String = project_key
        .chars()
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();
    let font_size = ((size as f32) * 0.42).round() as u32;
    rsx! {
        span {
            class: "jira-proj-avatar",
            style: "width: {size}px; height: {size}px; font-size: {font_size}px; --pa-hue: {hue};",
            "{txt}"
        }
    }
}

#[component]
pub fn UserAvatar(
    name: String,
    #[props(default = 24)] size: u32,
    #[props(default = false)] active: bool,
) -> Element {
    let hue = deterministic_hue(&name);
    let txt = initials(&name);
    let font_size = ((size as f32) * 0.42).round().max(9.0) as u32;
    let cls = if active {
        "jira-avatar on"
    } else {
        "jira-avatar"
    };
    rsx! {
        span {
            class: "{cls}",
            title: "@{name}",
            style: "width: {size}px; height: {size}px; font-size: {font_size}px; --av-hue: {hue};",
            "{txt}"
        }
    }
}

#[component]
pub fn EpicPill(label: String) -> Element {
    let mut h: u32 = 2166136261;
    for b in label.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    const EPIC_HUES: [u16; 5] = [268, 256, 280, 246, 292];
    let hue = EPIC_HUES[(h as usize) % EPIC_HUES.len()];
    rsx! {
        span {
            class: "jira-epic-pill",
            style: "--ep-hue: {hue};",
            "{label}"
        }
    }
}

#[component]
pub fn CreateIssueModal(
    transport: BrowserTransport,
    projects: Vec<Project>,
    default_project: String,
    states: Vec<WorkflowState>,
    cycles: Vec<CycleWithMetrics>,
    milestones: Vec<MilestoneWithMetrics>,
    templates: Vec<TicketTemplate>,
    user: String,
    on_close: EventHandler<()>,
    on_created: EventHandler<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut proj_key = use_signal(move || default_project.clone());
    let mut kind = use_signal(|| "task".to_owned());
    let mut state_slug = use_signal(String::new);
    let mut template_id = use_signal(String::new);
    let mut title = use_signal(String::new);
    let mut desc = use_signal(String::new);
    let mut prio = use_signal(|| "medium".to_owned());
    let mut assignee = use_signal(String::new);
    let mut cycle_id = use_signal(String::new);
    let mut milestone_id = use_signal(String::new);
    let mut labels_raw = use_signal(String::new);
    let mut points_raw = use_signal(String::new);
    let mut create_another = use_signal(|| false);
    let mut submitting = use_signal(|| false);

    let can_submit = !title().trim().is_empty() && !proj_key().trim().is_empty() && !submitting();

    rsx! {
        ModalLayer {
            label: "Create issue".to_owned(),
            on_close: move |_| on_close.call(()),
            div {
                class: "jira-create-modal",
                onclick: move |e| e.stop_propagation(),

                div { class: "jira-create-head",
                    h2 { "Create issue" }
                    button {
                        r#type: "button",
                        class: "iconbtn",
                        title: "Close",
                        onclick: move |_| on_close.call(()),
                        "×"
                    }
                }

                div { class: "jira-create-body",
                    p { class: "jira-create-hint", "Required fields are marked with an asterisk *" }

                    div { class: "jira-create-grid-2",
                        div { class: "desk-field",
                            label { "Project *" }
                            select {
                                value: "{proj_key}",
                                onchange: move |e| proj_key.set(e.value()),
                                for p in &projects {
                                    option { value: "{p.key}", selected: p.key == proj_key(), "{p.name} ({p.key})" }
                                }
                            }
                        }
                        div { class: "desk-field",
                            label { "Issue Type *" }
                            div { class: "jira-inline-field",
                                IssueTypeIcon { kind: kind(), size: 18 }
                                select {
                                    value: "{kind}",
                                    onchange: move |e| kind.set(e.value()),
                                    for (k, lbl) in [
                                        ("task", "Task"),
                                        ("todo", "Todo"),
                                        ("gap", "Gap"),
                                        ("story", "Story"),
                                        ("bug", "Bug"),
                                        ("epic", "Epic"),
                                        ("incident", "Incident"),
                                        ("chore", "Chore"),
                                    ] {
                                        option { value: "{k}", selected: k == kind(), "{lbl}" }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "jira-create-grid-2",
                        if !states.is_empty() {
                            div { class: "desk-field",
                                label { "Status" }
                                select {
                                    value: "{state_slug}",
                                    onchange: move |e| state_slug.set(e.value()),
                                    option { value: "", selected: state_slug().is_empty(), "Default workflow state" }
                                    for s in &states {
                                        option { value: "{s.slug}", selected: s.slug == state_slug(), "{s.name}" }
                                    }
                                }
                            }
                        }
                        if !templates.is_empty() {
                            div { class: "desk-field",
                                label { "Template" }
                                select {
                                    value: "{template_id}",
                                    onchange: move |e| template_id.set(e.value()),
                                    option { value: "", selected: template_id().is_empty(), "Blank issue" }
                                    for tpl in &templates {
                                        option { value: "{tpl.id}", selected: tpl.id == template_id(), "{tpl.name} ({tpl.kind})" }
                                    }
                                }
                            }
                        }
                    }

                    hr { class: "jira-divider" }

                    div { class: "desk-field",
                        label { "Summary *" }
                        input {
                            autofocus: true,
                            placeholder: "What needs to be done?",
                            value: "{title}",
                            oninput: move |e| title.set(e.value()),
                        }
                    }

                    div { class: "desk-field",
                        label { "Description" }
                        textarea {
                            rows: 6,
                            placeholder: "Add description, acceptance criteria, or reproduction steps (Markdown supported)…",
                            value: "{desc}",
                            oninput: move |e| desc.set(e.value()),
                        }
                    }

                    div { class: "jira-create-grid-2",
                        div { class: "desk-field",
                            label { "Assignee" }
                            div { class: "jira-inline-field",
                                input {
                                    placeholder: "Unassigned",
                                    value: "{assignee}",
                                    oninput: move |e| assignee.set(e.value()),
                                }
                                if !user.is_empty() {
                                    button {
                                        r#type: "button",
                                        class: "btn ghost sm",
                                        onclick: {
                                            let u = user.clone();
                                            move |_| assignee.set(u.clone())
                                        },
                                        "Assign to me"
                                    }
                                }
                            }
                        }
                        div { class: "desk-field",
                            label { "Priority" }
                            div { class: "jira-inline-field",
                                PriorityIcon { priority: prio(), size: 16 }
                                select {
                                    value: "{prio}",
                                    onchange: move |e| prio.set(e.value()),
                                    for (p, lbl) in [
                                        ("urgent", "Highest"),
                                        ("high", "High"),
                                        ("medium", "Medium"),
                                        ("low", "Low"),
                                        ("none", "None"),
                                    ] {
                                        option { value: "{p}", selected: p == prio(), "{lbl}" }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "jira-create-grid-3",
                        div { class: "desk-field",
                            label { "Sprint" }
                            select {
                                value: "{cycle_id}",
                                onchange: move |e| cycle_id.set(e.value()),
                                option { value: "", selected: cycle_id().is_empty(), "Backlog" }
                                for c in &cycles {
                                    if c.cycle.status != "completed" {
                                        option { value: "{c.cycle.id}", selected: c.cycle.id == cycle_id(), "#{c.cycle.number} {c.cycle.name}" }
                                    }
                                }
                            }
                        }
                        div { class: "desk-field",
                            label { "Fix Version / Release" }
                            select {
                                value: "{milestone_id}",
                                onchange: move |e| milestone_id.set(e.value()),
                                option { value: "", selected: milestone_id().is_empty(), "None" }
                                for m in &milestones {
                                    option { value: "{m.milestone.id}", selected: m.milestone.id == milestone_id(), "{m.milestone.name}" }
                                }
                            }
                        }
                        div { class: "desk-field",
                            label { "Story Points" }
                            input {
                                placeholder: "e.g. 3",
                                value: "{points_raw}",
                                oninput: move |e| points_raw.set(e.value()),
                            }
                        }
                    }

                    div { class: "desk-field",
                        label { "Labels" }
                        input {
                            placeholder: "backend, security, ui",
                            value: "{labels_raw}",
                            oninput: move |e| labels_raw.set(e.value()),
                        }
                    }
                }

                div { class: "jira-create-foot",
                    label { class: "jira-check-inline",
                        input {
                            r#type: "checkbox",
                            checked: create_another(),
                            onchange: move |e| create_another.set(e.checked()),
                        }
                        span { "Create another issue" }
                    }
                    div { class: "jira-create-actions",
                        button {
                            r#type: "button",
                            class: "btn ghost",
                            onclick: move |_| on_close.call(()),
                            "Cancel"
                        }
                        button {
                            r#type: "button",
                            class: "btn primary",
                            disabled: !can_submit,
                            onclick: {
                                let tr = transport.clone();
                                move |_| {
                                    let tr = tr.clone();
                                    let p = proj_key();
                                    let t = title();
                                    if t.trim().is_empty() || p.trim().is_empty() {
                                        return;
                                    }
                                    submitting.set(true);
                                    let k = kind();
                                    let st = state_slug();
                                    let tpl = template_id();
                                    let d = desc();
                                    let pr = prio();
                                    let asg = assignee();
                                    let cyc = cycle_id();
                                    let ms = milestone_id();
                                    let pts: Option<f64> = points_raw().trim().parse().ok();
                                    let lbls: Vec<String> = labels_raw()
                                        .split(',')
                                        .map(|s| s.trim().to_owned())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    let keep_open = create_another();
                                    spawn(async move {
                                        let mut body = serde_json::Map::new();
                                        body.insert("project".into(), json!(p));
                                        body.insert("title".into(), json!(t));
                                        body.insert("kind".into(), json!(k));
                                        body.insert("priority".into(), json!(pr));
                                        body.insert("description_md".into(), json!(d));
                                        body.insert("labels".into(), json!(lbls));
                                        if !st.is_empty() {
                                            body.insert("state".into(), json!(st));
                                        }
                                        if !tpl.is_empty() {
                                            body.insert("template_id".into(), json!(tpl));
                                        }
                                        if !asg.trim().is_empty() {
                                            body.insert("assignee".into(), json!(asg.trim()));
                                        }
                                        if !cyc.is_empty() {
                                            body.insert("cycle_id".into(), json!(cyc));
                                        }
                                        if !ms.is_empty() {
                                            body.insert("milestone_id".into(), json!(ms));
                                        }
                                        if let Some(pv) = pts {
                                            body.insert("estimate_points".into(), json!(pv));
                                        }
                                        match tr
                                            .request_json("POST", "/bff/v1/desk/tickets", Some(Value::Object(body)))
                                            .await
                                        {
                                            Ok(v) => {
                                                let created_key = v["key_text"].as_str().unwrap_or("").to_owned();
                                                title.set(String::new());
                                                desc.set(String::new());
                                                points_raw.set(String::new());
                                                submitting.set(false);
                                                on_created.call(created_key.clone());
                                                on_flash.call(Flash::success(format!("Created {created_key}")));
                                                if !keep_open {
                                                    on_close.call(());
                                                }
                                            }
                                            Err(e) => {
                                                submitting.set(false);
                                                on_flash.call(Flash::error(e.message));
                                            }
                                        }
                                    });
                                }
                            },
                            if submitting() { "Creating…" } else { "Create" }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_image_artifacts_by_mime_or_extension() {
        assert!(is_image_artifact("image/png", "blob"));
        assert!(is_image_artifact("IMAGE/WEBP", "blob"));
        assert!(is_image_artifact("application/octet-stream", "shot.PNG"));
        assert!(is_image_artifact("", "preview.jpeg"));
        assert!(is_image_artifact("", "anim.gif"));
        assert!(is_image_artifact("", "hero.webp"));
        assert!(is_image_artifact("", "diagram.svg"));
        assert!(!is_image_artifact(
            "application/octet-stream",
            "walkthrough.md"
        ));
        assert!(!is_image_artifact("text/plain", "notes.txt"));
    }
}

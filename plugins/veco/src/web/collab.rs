//! Repository collaboration views: Issues, Patches, Releases, and Wiki.

use crate::protocol::{
    CommentIssueReq, CreateIssueReq, CreatePatchReq, CreateReleaseReq, GitIssue, GitPatch,
    GitRepoSummary, MergePatchReq, RepoTab, ReviewPatchReq, SaveWikiReq, SetStateReq,
    UpdateIssueMetaReq,
};
use crate::state::VecoStore;
use crate::web::{archive_href, fmt_when, rel_time, render_diff_table};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

#[component]
pub fn RepoCollabSection(
    repo: GitRepoSummary,
    signed_in: bool,
    transport: BrowserTransport,
    store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let tab = store.read().active_tab;
    match tab {
        RepoTab::Issues => rsx! {
            IssuesSection { repo, signed_in, transport, store, on_flash }
        },
        RepoTab::Patches => rsx! {
            PatchesSection { repo, signed_in, transport, store, on_flash }
        },
        RepoTab::Releases => rsx! {
            ReleasesSection { repo, signed_in, transport, store, on_flash }
        },
        _ => rsx! {
            WikiSection { repo, signed_in, transport, store, on_flash }
        },
    }
}

// ---------------------------------------------------------------------------
// Issues List & Issue Detail
// ---------------------------------------------------------------------------

#[component]
fn IssuesSection(
    repo: GitRepoSummary,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut state_filter = use_signal(|| "open".to_owned());
    let mut query = use_signal(String::new);
    let mut show_new = use_signal(|| false);
    let mut new_title = use_signal(String::new);
    let mut new_labels = use_signal(String::new);
    let mut new_body = use_signal(String::new);

    let current = store.read().clone();
    let issues = current.issues.data().cloned().unwrap_or_default();

    if let Some(num) = current.active_issue_num
        && let Some(issue) = issues.iter().find(|i| i.number == num).cloned()
    {
        return rsx! {
            IssueDetailView { repo, issue, signed_in, transport, store, on_flash }
        };
    }

    let q_low = query().trim().to_ascii_lowercase();
    let matched: Vec<&GitIssue> = issues
        .iter()
        .filter(|i| {
            q_low.is_empty()
                || i.title.to_ascii_lowercase().contains(&q_low)
                || i.body.to_ascii_lowercase().contains(&q_low)
                || i.author.to_ascii_lowercase().contains(&q_low)
                || i.labels
                    .iter()
                    .any(|l| l.to_ascii_lowercase().contains(&q_low))
        })
        .collect();
    let open_n = matched.iter().filter(|i| i.state == "open").count();
    let closed_n = matched.iter().filter(|i| i.state != "open").count();
    let shown: Vec<GitIssue> = matched
        .into_iter()
        .filter(|i| {
            if state_filter() == "open" {
                i.state == "open"
            } else {
                i.state != "open"
            }
        })
        .cloned()
        .collect();

    rsx! {
        div { class: "toolbar",
            div { class: "joined",
                input {
                    placeholder: "Search...",
                    value: "{query}",
                    oninput: move |e| query.set(e.value()),
                }
                button { r#type: "button", class: "ghost", aria_label: "Search",
                    Icon { name: "search".to_owned(), size: 15 }
                }
            }
            if signed_in {
                button {
                    r#type: "button",
                    class: "gbtn sm primary",
                    onclick: move |_| show_new.set(!show_new()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "New Issue" }
                }
            }
        }

        if signed_in && show_new() {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { "New Issue" }
                    button { r#type: "button", class: "blob-icon-btn", onclick: move |_| show_new.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "stack",
                        div { class: "fields",
                            label { "title" }
                            input { placeholder: "Short summary of the issue", value: "{new_title}", oninput: move |e| new_title.set(e.value()) }
                            label { "labels" }
                            input { placeholder: "bug, enhancement", value: "{new_labels}", oninput: move |e| new_labels.set(e.value()) }
                        }
                        textarea { placeholder: "Describe the issue in Markdown…", value: "{new_body}", oninput: move |e| new_body.set(e.value()) }
                        div { class: "actions",
                            {
                                let rn = repo.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let labels: Vec<String> = new_labels()
                                                .split(',')
                                                .map(|s| s.trim().to_owned())
                                                .filter(|s| !s.is_empty())
                                                .collect();
                                            let req = CreateIssueReq {
                                                title: new_title().trim().to_owned(),
                                                body: new_body(),
                                                labels,
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.create_issue(&client, rname, req).await {
                                                    Ok(r) => {
                                                        new_title.set(String::new());
                                                        new_labels.set(String::new());
                                                        new_body.set(String::new());
                                                        show_new.set(false);
                                                        on_flash.call(Flash::success(r.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Open issue"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "issue-filter-bar",
            div { class: "seg", role: "group",
                button {
                    r#type: "button",
                    class: if state_filter() == "open" { "on" } else { "" },
                    onclick: move |_| state_filter.set("open".to_owned()),
                    Icon { name: "issue".to_owned(), size: 14 }
                    span { " {open_n} Open" }
                }
                button {
                    r#type: "button",
                    class: if state_filter() == "closed" { "on" } else { "" },
                    onclick: move |_| state_filter.set("closed".to_owned()),
                    Icon { name: "issue-closed".to_owned(), size: 14 }
                    span { " {closed_n} Closed" }
                }
            }
        }

        div { class: "issue-box",
            if shown.is_empty() {
                div { class: "gbox-body empty", style: "text-align:center;padding:var(--s6) var(--s4)",
                    strong { "No results" }
                    div { class: "mute", style: "font-size:var(--site-font-small)", "Try adjusting your search filters." }
                }
            } else {
                for issue in shown {
                    {
                        let num = issue.number;
                        let is_open = issue.state == "open";
                        rsx! {
                            div { class: "issue-row",
                                span { class: if is_open { "issue-icon open" } else { "issue-icon closed" },
                                    Icon { name: if is_open { "issue".to_owned() } else { "issue-closed".to_owned() }, size: 16 }
                                }
                                div { class: "issue-main",
                                    div { class: "issue-title-line",
                                        a {
                                            class: "issue-title",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                store.write().active_issue_num = Some(num);
                                            },
                                            "{issue.title}"
                                        }
                                        span { class: "mute", "#{issue.number}" }
                                        if !issue.labels.is_empty() {
                                            span { class: "tag-list",
                                                for l in &issue.labels {
                                                    Badge { label: l.clone(), tone: StatusTone::None }
                                                }
                                            }
                                        }
                                    }
                                    div { class: "issue-sub",
                                        span { "opened {rel_time(&issue.created_at)} by {issue.author}" }
                                    }
                                }
                                div { class: "issue-meta",
                                    if !issue.assignees.is_empty() {
                                        span { class: "mute inline-actions", style: "gap:4px",
                                            Icon { name: "user".to_owned(), size: 13 }
                                            span { "{issue.assignees.join(\", \")}" }
                                        }
                                    }
                                    span { class: "mute inline-actions", style: "gap:4px",
                                        Icon { name: "comment".to_owned(), size: 14 }
                                        span { "{issue.comments.len()}" }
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
fn IssueDetailView(
    repo: GitRepoSummary,
    issue: GitIssue,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut comment_body = use_signal(String::new);
    let mut labels_input = use_signal(|| issue.labels.join(", "));
    let mut assignees_input = use_signal(|| issue.assignees.join(", "));
    let is_open = issue.state == "open";
    let issue_id = if issue.id.is_empty() {
        issue.number.to_string()
    } else {
        issue.id.clone()
    };

    rsx! {
        div { class: "detail-head", style: "margin-bottom:var(--s4)",
            div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap",
                h2 {
                    "{issue.title} "
                    span { class: "mute", "#{issue.number}" }
                }
                button {
                    r#type: "button",
                    class: "gbtn sm ghost",
                    onclick: move |_| store.write().active_issue_num = None,
                    "← All Issues"
                }
            }
            div { class: "inline-actions mute",
                Badge {
                    label: issue.state.clone(),
                    tone: if is_open { StatusTone::Ok } else { StatusTone::None },
                }
                span {
                    b { "{issue.author}" }
                    " opened this issue {rel_time(&issue.created_at)} · {issue.comments.len()} comment(s)"
                }
            }
        }

        div { class: "cols detail-cols", style: "grid-template-columns:minmax(0,1fr) 260px",
            div {
                div { class: "timeline",
                    div { class: "tcard",
                        div { class: "th",
                            span { class: "inline-actions",
                                b { "{issue.author}" }
                                span { class: "mute", title: "{fmt_when(&issue.created_at)}", "commented {rel_time(&issue.created_at)}" }
                            }
                            Badge { label: "author".to_owned(), tone: StatusTone::None }
                        }
                        if let Some(html) = &issue.body_html {
                            div { class: "tb prose", dangerous_inner_html: "{html}" }
                        } else {
                            div { class: "tb prose",
                                if issue.body.is_empty() { "No description provided." } else { "{issue.body}" }
                            }
                        }
                    }

                    for c in &issue.comments {
                        div { class: "tcard",
                            div { class: "th",
                                span { class: "inline-actions",
                                    b { "{c.author}" }
                                    span { class: "mute", title: "{fmt_when(&c.created_at)}", "commented {rel_time(&c.created_at)}" }
                                }
                            }
                            if let Some(html) = &c.body_html {
                                div { class: "tb prose", dangerous_inner_html: "{html}" }
                            } else {
                                div { class: "tb prose", "{c.body}" }
                            }
                        }
                    }
                }

                if signed_in {
                    div { class: "gbox",
                        div { class: "gbox-head",
                            span { "Add comment" }
                            span { class: "mute", style: "font-weight:400;font-size:var(--site-font-tiny)", "Markdown supported" }
                        }
                        div { class: "gbox-body",
                            div { class: "stack",
                                textarea {
                                    placeholder: "Leave a comment in Markdown…",
                                    value: "{comment_body}",
                                    oninput: move |e| comment_body.set(e.value()),
                                }
                                div { class: "actions",
                                    {
                                        let rn = repo.full_name.clone();
                                        let iid = issue_id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                onclick: move |_| {
                                                    let body = comment_body().trim().to_owned();
                                                    if body.is_empty() {
                                                        return;
                                                    }
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let req = CommentIssueReq { id: iid.clone(), body };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.comment_issue(&client, &rname, req).await {
                                                            Ok(r) => {
                                                                comment_body.set(String::new());
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Comment"
                                            }
                                        }
                                    }
                                    {
                                        let rn = repo.full_name.clone();
                                        let iid = issue_id.clone();
                                        let next_state = if is_open { "closed" } else { "open" };
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: if is_open { "gbtn sm danger" } else { "gbtn sm" },
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let req = SetStateReq {
                                                        id: iid.clone(),
                                                        state: next_state.to_owned(),
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.set_issue_state(&client, &rname, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                if is_open { "Close issue" } else { "Reopen issue" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            aside { class: "side",
                div { class: "gbox",
                    div { class: "gbox-head",
                        span { class: "inline-actions", Icon { name: "tag".to_owned(), size: 15 } span { "Labels" } }
                    }
                    div { class: "gbox-body",
                        if issue.labels.is_empty() {
                            span { class: "mute", "None yet" }
                        } else {
                            div { class: "tag-list",
                                for l in &issue.labels {
                                    Badge { label: l.clone(), tone: StatusTone::None }
                                }
                            }
                        }
                        if signed_in {
                            details { class: "inline-meta-edit",
                                summary { Icon { name: "edit".to_owned(), size: 12 } span { "Edit" } }
                                div { class: "stack meta-form",
                                    input {
                                        placeholder: "bug, enhancement",
                                        value: "{labels_input}",
                                        oninput: move |e| labels_input.set(e.value()),
                                    }
                                    {
                                        let rn = repo.full_name.clone();
                                        let iid = issue_id.clone();
                                        let cur_labels = issue.labels.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "small",
                                                onclick: move |_| {
                                                    let wanted: Vec<String> = labels_input()
                                                        .split(',')
                                                        .map(|s| s.trim().to_owned())
                                                        .filter(|s| !s.is_empty())
                                                        .collect();
                                                    let add: Vec<String> = wanted
                                                        .iter()
                                                        .filter(|l| !cur_labels.contains(l))
                                                        .cloned()
                                                        .collect();
                                                    let remove: Vec<String> = cur_labels
                                                        .iter()
                                                        .filter(|l| !wanted.contains(l))
                                                        .cloned()
                                                        .collect();
                                                    let req = UpdateIssueMetaReq {
                                                        id: iid.clone(),
                                                        title: None,
                                                        add_labels: add,
                                                        remove_labels: remove,
                                                        add_assignees: Vec::new(),
                                                        remove_assignees: Vec::new(),
                                                    };
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.update_issue_meta(&client, &rname, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "gbox",
                    div { class: "gbox-head",
                        span { class: "inline-actions", Icon { name: "user".to_owned(), size: 15 } span { "Assignees" } }
                    }
                    div { class: "gbox-body",
                        if issue.assignees.is_empty() {
                            span { class: "mute", "No one assigned" }
                        } else {
                            div { class: "tag-list",
                                for a in &issue.assignees {
                                    Badge { label: a.clone(), tone: StatusTone::None }
                                }
                            }
                        }
                        if signed_in {
                            details { class: "inline-meta-edit",
                                summary { Icon { name: "edit".to_owned(), size: 12 } span { "Edit" } }
                                div { class: "stack meta-form",
                                    input {
                                        placeholder: "alice, bob",
                                        value: "{assignees_input}",
                                        oninput: move |e| assignees_input.set(e.value()),
                                    }
                                    {
                                        let rn = repo.full_name.clone();
                                        let iid = issue_id.clone();
                                        let cur_a = issue.assignees.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "small",
                                                onclick: move |_| {
                                                    let wanted: Vec<String> = assignees_input()
                                                        .split(',')
                                                        .map(|s| s.trim().to_owned())
                                                        .filter(|s| !s.is_empty())
                                                        .collect();
                                                    let add: Vec<String> = wanted
                                                        .iter()
                                                        .filter(|a| !cur_a.contains(a))
                                                        .cloned()
                                                        .collect();
                                                    let remove: Vec<String> = cur_a
                                                        .iter()
                                                        .filter(|a| !wanted.contains(a))
                                                        .cloned()
                                                        .collect();
                                                    let req = UpdateIssueMetaReq {
                                                        id: iid.clone(),
                                                        title: None,
                                                        add_labels: Vec::new(),
                                                        remove_labels: Vec::new(),
                                                        add_assignees: add,
                                                        remove_assignees: remove,
                                                    };
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.update_issue_meta(&client, &rname, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Save"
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

// ---------------------------------------------------------------------------
// Patches List & Patch Detail (Conversation | Commits | Files Changed)
// ---------------------------------------------------------------------------

#[component]
fn PatchesSection(
    repo: GitRepoSummary,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut state_filter = use_signal(|| "open".to_owned());
    let mut query = use_signal(String::new);
    let mut show_new = use_signal(|| false);
    let mut np_title = use_signal(String::new);
    let mut np_head = use_signal(String::new);
    let mut np_base = use_signal(|| repo.default_branch.clone());
    let mut np_body = use_signal(String::new);

    let current = store.read().clone();
    let patches = current.patches.data().cloned().unwrap_or_default();

    if let Some(num) = current.active_patch_num
        && let Some(patch) = patches.iter().find(|p| p.number == num).cloned()
    {
        return rsx! {
            PatchDetailView { repo, patch, signed_in, transport, store, on_flash }
        };
    }

    let q_low = query().trim().to_ascii_lowercase();
    let matched: Vec<&GitPatch> = patches
        .iter()
        .filter(|p| {
            q_low.is_empty()
                || p.title.to_ascii_lowercase().contains(&q_low)
                || p.head_branch.to_ascii_lowercase().contains(&q_low)
                || p.author.to_ascii_lowercase().contains(&q_low)
        })
        .collect();
    let open_n = matched.iter().filter(|p| p.state == "open").count();
    let merged_n = matched.iter().filter(|p| p.state == "merged").count();
    let closed_n = matched.iter().filter(|p| p.state == "closed").count();
    let shown: Vec<GitPatch> = matched
        .into_iter()
        .filter(|p| p.state == state_filter())
        .cloned()
        .collect();

    rsx! {
        div { class: "toolbar",
            div { class: "joined",
                input { placeholder: "Search patches...", value: "{query}", oninput: move |e| query.set(e.value()) }
                button { r#type: "button", class: "ghost", Icon { name: "search".to_owned(), size: 15 } }
            }
            if signed_in {
                button {
                    r#type: "button",
                    class: "gbtn sm primary",
                    onclick: move |_| show_new.set(!show_new()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "New Patch" }
                }
            }
        }

        if signed_in && show_new() {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { "New Patch" }
                    button { r#type: "button", class: "blob-icon-btn", onclick: move |_| show_new.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "stack",
                        div { class: "fields",
                            label { "title" }
                            input { placeholder: "Patch title", value: "{np_title}", oninput: move |e| np_title.set(e.value()) }
                            label { "head branch" }
                            input { placeholder: "feat/change", value: "{np_head}", oninput: move |e| np_head.set(e.value()) }
                            label { "base branch" }
                            input { value: "{np_base}", oninput: move |e| np_base.set(e.value()) }
                        }
                        textarea { placeholder: "Describe these changes…", value: "{np_body}", oninput: move |e| np_body.set(e.value()) }
                        div { class: "actions",
                            {
                                let rn = repo.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let req = CreatePatchReq {
                                                title: np_title().trim().to_owned(),
                                                body: np_body(),
                                                head_branch: np_head().trim().to_owned(),
                                                base_branch: np_base().trim().to_owned(),
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.create_patch(&client, rname, req).await {
                                                    Ok(r) => {
                                                        np_title.set(String::new());
                                                        np_head.set(String::new());
                                                        np_body.set(String::new());
                                                        show_new.set(false);
                                                        on_flash.call(Flash::success(r.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Create patch"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "issue-filter-bar",
            div { class: "seg", role: "group",
                button {
                    r#type: "button",
                    class: if state_filter() == "open" { "on" } else { "" },
                    onclick: move |_| state_filter.set("open".to_owned()),
                    Icon { name: "pr".to_owned(), size: 14 }
                    span { " {open_n} Open" }
                }
                button {
                    r#type: "button",
                    class: if state_filter() == "merged" { "on" } else { "" },
                    onclick: move |_| state_filter.set("merged".to_owned()),
                    Icon { name: "pr-merged".to_owned(), size: 14 }
                    span { " {merged_n} Merged" }
                }
                button {
                    r#type: "button",
                    class: if state_filter() == "closed" { "on" } else { "" },
                    onclick: move |_| state_filter.set("closed".to_owned()),
                    Icon { name: "pr-closed".to_owned(), size: 14 }
                    span { " {closed_n} Closed" }
                }
            }
        }

        div { class: "issue-box",
            if shown.is_empty() {
                div { class: "gbox-body empty", style: "text-align:center;padding:var(--s6) var(--s4)",
                    strong { "No results" }
                    div { class: "mute", style: "font-size:var(--site-font-small)", "Try adjusting your search filters." }
                }
            } else {
                for patch in shown {
                    {
                        let num = patch.number;
                        let icon = match patch.state.as_str() {
                            "merged" => "pr-merged",
                            "closed" => "pr-closed",
                            _ => "pr",
                        };
                        let st_tone = match patch.state.as_str() {
                            "open" => StatusTone::Ok,
                            "closed" => StatusTone::Fail,
                            _ => StatusTone::None,
                        };
                        rsx! {
                            div { class: "issue-row",
                                span { class: "issue-icon {patch.state}",
                                    Icon { name: icon.to_owned(), size: 16 }
                                }
                                div { class: "issue-main",
                                    div { class: "issue-title-line",
                                        a {
                                            class: "issue-title",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                store.write().active_patch_num = Some(num);
                                            },
                                            "{patch.title}"
                                        }
                                        span { class: "mute", "#{patch.number}" }
                                        span { class: "tag-list",
                                            Badge { label: patch.state.clone(), tone: st_tone }
                                            for l in &patch.labels {
                                                Badge { label: l.clone(), tone: StatusTone::None }
                                            }
                                        }
                                    }
                                    div { class: "issue-sub",
                                        code { "{patch.head_branch}" }
                                        " → "
                                        code { "{patch.base_branch}" }
                                        " · by {patch.author} · updated {rel_time(&patch.updated_at)}"
                                    }
                                }
                                div { class: "issue-meta",
                                    span { class: "mute inline-actions", style: "gap:4px",
                                        Icon { name: "comment".to_owned(), size: 14 }
                                        span { "{patch.comments.len() + patch.reviews.len()}" }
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
fn PatchDetailView(
    repo: GitRepoSummary,
    patch: GitPatch,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut sub = use_signal(|| "conversation".to_owned());
    let mut split = use_signal(|| false);
    let mut merge_method = use_signal(|| "merge".to_owned());
    let mut verdict = use_signal(|| "comment".to_owned());
    let mut rev_path = use_signal(String::new);
    let mut rev_line = use_signal(String::new);
    let mut rev_body = use_signal(String::new);

    let total_add: u32 = patch.files.iter().map(|f| f.additions).sum();
    let total_del: u32 = patch.files.iter().map(|f| f.deletions).sum();
    let patch_id = if patch.id.is_empty() {
        patch.number.to_string()
    } else {
        patch.id.clone()
    };

    let mut latest_reviewers: BTreeMap<String, String> = BTreeMap::new();
    for r in &patch.reviews {
        latest_reviewers.insert(r.author.clone(), r.verdict.clone());
    }

    let ok_checks = patch.checks.iter().filter(|c| c.state == "success").count();
    let any_fail = patch.checks.iter().any(|c| c.state == "failure");
    let check_tone = if any_fail {
        StatusTone::Fail
    } else if ok_checks == patch.checks.len() {
        StatusTone::Ok
    } else {
        StatusTone::Warn
    };

    rsx! {
        div { class: "detail-head", style: "margin-bottom:var(--s3)",
            div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap",
                h2 {
                    "{patch.title} "
                    span { class: "mute", "#{patch.number}" }
                }
                button {
                    r#type: "button",
                    class: "gbtn sm ghost",
                    onclick: move |_| store.write().active_patch_num = None,
                    "← All Patches"
                }
            }
            div { class: "inline-actions mute",
                Badge {
                    label: patch.state.clone(),
                    tone: match patch.state.as_str() {
                        "open" => StatusTone::Ok,
                        "closed" => StatusTone::Fail,
                        _ => StatusTone::None,
                    },
                }
                span {
                    code { "{patch.head_branch}" }
                    " → "
                    code { "{patch.base_branch}" }
                }
                span {
                    "by "
                    b { "{patch.author}" }
                    " · {rel_time(&patch.created_at)} · "
                    span { class: "diff-stat-add", "+{total_add}" }
                    " / "
                    span { class: "diff-stat-del", "-{total_del}" }
                }
            }
        }

        div { class: "patch-subtabs",
            nav { class: "tabs", aria_label: "Patch sections",
                button {
                    r#type: "button",
                    class: if sub() == "conversation" { "on" } else { "" },
                    onclick: move |_| sub.set("conversation".to_owned()),
                    Icon { name: "comment".to_owned(), size: 15 }
                    span { class: "label", "Conversation" }
                    span { class: "count", "{patch.reviews.len() + patch.comments.len()}" }
                }
                button {
                    r#type: "button",
                    class: if sub() == "files" { "on" } else { "" },
                    onclick: move |_| sub.set("files".to_owned()),
                    Icon { name: "file-diff".to_owned(), size: 15 }
                    span { class: "label", "Files Changed" }
                    span { class: "count", "{patch.files.len()}" }
                }
            }
        }

        if sub() == "files" {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { class: "inline-actions",
                        Icon { name: "file-diff".to_owned(), size: 15 }
                        span { "Changed files ({patch.files.len()})" }
                    }
                    div { class: "inline-actions",
                        span { class: "nowrap",
                            span { class: "diff-stat-add", "+{total_add}" }
                            " / "
                            span { class: "diff-stat-del", "-{total_del}" }
                        }
                        div { class: "seg diff-style-seg",
                            button { r#type: "button", class: if !split() { "on" } else { "" }, onclick: move |_| split.set(false),
                                Icon { name: "list".to_owned(), size: 13 }
                                span { "Unified" }
                            }
                            button { r#type: "button", class: if split() { "on" } else { "" }, onclick: move |_| split.set(true),
                                Icon { name: "split".to_owned(), size: 13 }
                                span { "Split" }
                            }
                        }
                    }
                }
            }
            if patch.files.is_empty() {
                div { class: "gbox", div { class: "gbox-body empty", "No file diffs attached to this patch." } }
            } else {
                for f in &patch.files {
                    details { class: "diff-card", open: true,
                        summary { class: "diff-head",
                            span { class: "inline-actions",
                                Icon { name: "chevron-down".to_owned(), size: 14, class: "diff-chev".to_owned() }
                                Icon { name: "file".to_owned(), size: 14 }
                                code { "{f.path}" }
                                Badge {
                                    label: f.status.clone(),
                                    tone: match f.status.as_str() {
                                        "added" => StatusTone::Ok,
                                        "deleted" => StatusTone::Fail,
                                        _ => StatusTone::None,
                                    },
                                }
                            }
                            span { class: "nowrap",
                                span { class: "diff-stat-add", "+{f.additions}" }
                                " / "
                                span { class: "diff-stat-del", "-{f.deletions}" }
                            }
                        }
                        {render_diff_table(&f.patch, split())}
                    }
                }
            }
        } else {
            div { class: "cols detail-cols", style: "grid-template-columns:minmax(0,1fr) 260px",
                div {
                    div { class: "timeline",
                        div { class: "tcard",
                            div { class: "th",
                                span { class: "inline-actions",
                                    b { "{patch.author}" }
                                    span { class: "mute", "proposed " code { "{patch.head_branch}" } " → " code { "{patch.base_branch}" } }
                                }
                                span { class: "mute", "{rel_time(&patch.created_at)}" }
                            }
                            if let Some(html) = &patch.body_html {
                                div { class: "tb prose", dangerous_inner_html: "{html}" }
                            } else {
                                div { class: "tb prose",
                                    if patch.body.is_empty() { "No description provided." } else { "{patch.body}" }
                                }
                            }
                        }

                        for r in &patch.reviews {
                            div { class: "tcard",
                                div { class: "th",
                                    span { class: "inline-actions",
                                        b { "{r.author}" }
                                        Badge {
                                            label: r.verdict.replace('_', " "),
                                            tone: match r.verdict.as_str() {
                                                "approved" => StatusTone::Ok,
                                                "changes_requested" => StatusTone::Fail,
                                                _ => StatusTone::None,
                                            },
                                        }
                                        if let Some(p) = &r.path {
                                            {
                                                let loc = match r.line {
                                                    Some(l) => format!("{p}:{l}"),
                                                    None => p.clone(),
                                                };
                                                rsx! { code { "{loc}" } }
                                            }
                                        }
                                    }
                                    span { class: "mute", "{rel_time(&r.created_at)}" }
                                }
                                div { class: "tb prose", "{r.body}" }
                            }
                        }

                        for c in &patch.comments {
                            div { class: "tcard",
                                div { class: "th",
                                    b { "{c.author}" }
                                    span { class: "mute", "{rel_time(&c.created_at)}" }
                                }
                                div { class: "tb prose", "{c.body}" }
                            }
                        }
                    }

                    if !patch.checks.is_empty() {
                        div { class: "checks-box",
                            div { class: "gbox-head",
                                span { class: "inline-actions",
                                    StatusDot { tone: check_tone }
                                    span { "CI Checks" }
                                }
                                Badge { label: format!("{ok_checks}/{} passed", patch.checks.len()), tone: check_tone }
                            }
                            for chk in &patch.checks {
                                {
                                    let t = match chk.state.as_str() {
                                        "success" => StatusTone::Ok,
                                        "pending" => StatusTone::Warn,
                                        _ => StatusTone::Fail,
                                    };
                                    rsx! {
                                        div { class: "issue-row",
                                            span { class: "issue-icon", StatusDot { tone: t } }
                                            div { class: "issue-main",
                                                b { "{chk.context}" }
                                                " "
                                                span { class: "mute", "{chk.description}" }
                                            }
                                            div { class: "issue-meta",
                                                Badge { label: chk.state.clone(), tone: t }
                                                if let Some(url) = &chk.target_url {
                                                    a { href: "{url}", target: "_blank", rel: "noreferrer noopener", "Details" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if signed_in && patch.state == "open" {
                        div { class: "gbox", style: "margin-bottom:var(--s4)",
                            div { class: "gbox-head",
                                span { class: "inline-actions",
                                    StatusDot { tone: if patch.mergeable { StatusTone::Ok } else { StatusTone::Warn } }
                                    span { if patch.mergeable { "Ready to merge" } else { "Check mergeability" } }
                                }
                                span { class: "mute", code { "{patch.head_branch}" } " → " code { "{patch.base_branch}" } }
                            }
                            div { class: "gbox-body",
                                div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap",
                                    div { class: "inline-actions", style: "gap:8px",
                                        select {
                                            value: "{merge_method}",
                                            onchange: move |e| merge_method.set(e.value()),
                                            option { value: "merge", "Merge commit" }
                                            option { value: "squash", "Squash & merge" }
                                            option { value: "rebase", "Rebase & merge" }
                                        }
                                        {
                                            let rn = repo.full_name.clone();
                                            let pid = patch_id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "small",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        let req = MergePatchReq {
                                                            id: pid.clone(),
                                                            strategy: merge_method(),
                                                        };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.merge_patch(&client, &rname, req).await {
                                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    Icon { name: "pr-merged".to_owned(), size: 14 }
                                                    span { "Merge Patch" }
                                                }
                                            }
                                        }
                                    }
                                    {
                                        let rn = repo.full_name.clone();
                                        let pid = patch_id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "small danger",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let req = SetStateReq {
                                                        id: pid.clone(),
                                                        state: "closed".to_owned(),
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.set_patch_state(&client, &rname, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                Icon { name: "pr-closed".to_owned(), size: 14 }
                                                span { "Close Patch" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if signed_in && patch.state == "closed" {
                        div { class: "gbox", style: "margin-bottom:var(--s4)",
                            div { class: "gbox-body",
                                div { class: "inline-actions", style: "justify-content:space-between",
                                    span { class: "mute", "This patch was closed without merging." }
                                    {
                                        let rn = repo.full_name.clone();
                                        let pid = patch_id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "small",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let req = SetStateReq {
                                                        id: pid.clone(),
                                                        state: "open".to_owned(),
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.set_patch_state(&client, &rname, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                Icon { name: "pr".to_owned(), size: 14 }
                                                span { "Reopen Patch" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if signed_in {
                        div { class: "gbox",
                            div { class: "gbox-head",
                                span { "Submit Review or Comment" }
                                span { class: "mute", style: "font-weight:400;font-size:var(--site-font-tiny)", "Markdown supported" }
                            }
                            div { class: "gbox-body",
                                div { class: "stack",
                                    div { class: "fields",
                                        label { "verdict" }
                                        select {
                                            value: "{verdict}",
                                            onchange: move |e| verdict.set(e.value()),
                                            option { value: "comment", "Comment" }
                                            option { value: "approved", "Approve" }
                                            option { value: "changes_requested", "Request changes" }
                                        }
                                        label { "file path" }
                                        select {
                                            value: "{rev_path}",
                                            onchange: move |e| rev_path.set(e.value()),
                                            option { value: "", "General review (no file)" }
                                            for f in &patch.files {
                                                option { value: "{f.path}", "{f.path}" }
                                            }
                                        }
                                        label { "line" }
                                        input {
                                            r#type: "number",
                                            placeholder: "Optional line number",
                                            value: "{rev_line}",
                                            oninput: move |e| rev_line.set(e.value()),
                                        }
                                    }
                                    textarea {
                                        placeholder: "Leave review feedback…",
                                        value: "{rev_body}",
                                        oninput: move |e| rev_body.set(e.value()),
                                    }
                                    div { class: "actions",
                                        {
                                            let rn = repo.full_name.clone();
                                            let pid = patch_id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    onclick: move |_| {
                                                        let body = rev_body().trim().to_owned();
                                                        if body.is_empty() {
                                                            return;
                                                        }
                                                        let p = rev_path().trim().to_owned();
                                                        let req = ReviewPatchReq {
                                                            id: pid.clone(),
                                                            verdict: verdict(),
                                                            body,
                                                            path: (!p.is_empty()).then_some(p),
                                                            line: rev_line().trim().parse::<u32>().ok(),
                                                        };
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.review_patch(&client, &rname, req).await {
                                                                Ok(r) => {
                                                                    rev_body.set(String::new());
                                                                    rev_line.set(String::new());
                                                                    on_flash.call(Flash::success(r.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Submit review"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                aside { class: "side",
                    div { class: "gbox",
                        div { class: "gbox-head",
                            span { class: "inline-actions", Icon { name: "user".to_owned(), size: 15 } span { "Reviewers" } }
                        }
                        div { class: "gbox-body",
                            if latest_reviewers.is_empty() {
                                span { class: "mute", "No reviews yet" }
                            } else {
                                dl { class: "kv",
                                    for (author, v) in latest_reviewers {
                                        dt { "{author}" }
                                        dd {
                                            Badge {
                                                label: v.replace('_', " "),
                                                tone: match v.as_str() {
                                                    "approved" => StatusTone::Ok,
                                                    "changes_requested" => StatusTone::Fail,
                                                    _ => StatusTone::None,
                                                },
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "gbox",
                        div { class: "gbox-head",
                            span { class: "inline-actions", Icon { name: "branch".to_owned(), size: 15 } span { "Branches" } }
                        }
                        div { class: "gbox-body",
                            dl { class: "kv",
                                dt { "Head" } dd { code { "{patch.head_branch}" } }
                                dt { "Base" } dd { code { "{patch.base_branch}" } }
                                dt { "Mergeable" }
                                dd {
                                    Badge {
                                        label: if patch.mergeable { "clean".to_owned() } else { "check".to_owned() },
                                        tone: if patch.mergeable { StatusTone::Ok } else { StatusTone::Warn },
                                    }
                                }
                                dt { "Diff" } dd { "{patch.files.len()} files (+{total_add} / -{total_del})" }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Releases View (.release-switch-bar + .release-list > .release-entry)
// ---------------------------------------------------------------------------

#[component]
fn ReleasesSection(
    repo: GitRepoSummary,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut show_new = use_signal(|| false);
    let mut tag_name = use_signal(String::new);
    let mut title = use_signal(String::new);
    let mut body = use_signal(String::new);
    let mut prerelease = use_signal(|| false);
    let mut draft = use_signal(|| false);

    let releases = store.read().releases.data().cloned().unwrap_or_default();
    let c_tags = transport.clone();

    rsx! {
        div { class: "release-switch-bar",
            div { class: "seg",
                button { r#type: "button", class: "on", "{releases.len()} Releases" }
                button {
                    r#type: "button",
                    onclick: move |_| {
                        let client = c_tags.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            st.active_tab = RepoTab::Tags;
                            st.load_active_tab(&client).await;
                            store.set(st);
                        });
                    },
                    "{repo.tags.len()} Tags"
                }
            }
            if signed_in {
                button {
                    r#type: "button",
                    class: "gbtn sm primary",
                    onclick: move |_| show_new.set(!show_new()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "New Release" }
                }
            }
        }

        if signed_in && show_new() {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { "Publish Release" }
                    button { r#type: "button", class: "blob-icon-btn", onclick: move |_| show_new.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "stack",
                        div { class: "fields",
                            label { "tag name" }
                            input { placeholder: "v0.9.1", value: "{tag_name}", oninput: move |e| tag_name.set(e.value()) }
                            label { "title" }
                            input { placeholder: "Release v0.9.1", value: "{title}", oninput: move |e| title.set(e.value()) }
                        }
                        textarea { placeholder: "Release notes in Markdown…", value: "{body}", oninput: move |e| body.set(e.value()) }
                        div { class: "options",
                            label { class: "choice",
                                input { r#type: "checkbox", checked: prerelease(), onchange: move |_| prerelease.set(!prerelease()) }
                                b { "Pre-release" }
                                span { "mark this release as not production ready" }
                            }
                            label { class: "choice",
                                input { r#type: "checkbox", checked: draft(), onchange: move |_| draft.set(!draft()) }
                                b { "Draft" }
                                span { "save without publishing publicly" }
                            }
                        }
                        div { class: "actions",
                            {
                                let rn = repo.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let req = CreateReleaseReq {
                                                tag_name: tag_name().trim().to_owned(),
                                                title: title().trim().to_owned(),
                                                body: body(),
                                                draft: draft(),
                                                prerelease: prerelease(),
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.create_release(&client, rname, req).await {
                                                    Ok(r) => {
                                                        tag_name.set(String::new());
                                                        title.set(String::new());
                                                        body.set(String::new());
                                                        show_new.set(false);
                                                        on_flash.call(Flash::success(r.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Publish release"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if releases.is_empty() {
            div { class: "gbox",
                div { class: "gbox-body empty", style: "text-align:center;padding:var(--s6) var(--s4)",
                    strong { "No releases published yet." }
                }
            }
        } else {
            div { class: "release-list",
                for rel in releases {
                    {
                        let tag_open = rel.tag_name.clone();
                        let tag_del = rel.tag_name.clone();
                        let rn = repo.full_name.clone();
                        let c1 = transport.clone();
                        let c2 = transport.clone();
                        let total_assets = rel.assets.len() + 2;
                        rsx! {
                            article { class: "release-entry",
                                div { class: "release-meta-col",
                                    a {
                                        class: "release-tag-link",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            let client = c1.clone();
                                            let tag = tag_open.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                st.active_tab = RepoTab::Code;
                                                st.switch_ref(&client, tag).await;
                                                store.set(st);
                                            });
                                        },
                                        Icon { name: "tag".to_owned(), size: 14 }
                                        span { "{rel.tag_name}" }
                                    }
                                    span { class: "mute", style: "font-size:var(--site-font-tiny)", title: "{fmt_when(&rel.published_at)}", "{rel_time(&rel.published_at)}" }
                                }
                                div { class: "release-detail-col",
                                    div { class: "release-title-row",
                                        div { class: "inline-actions", style: "gap:8px",
                                            h3 { class: "release-title", "{rel.title}" }
                                            if rel.prerelease { Badge { label: "pre-release".to_owned(), tone: StatusTone::Warn } }
                                            if rel.draft { Badge { label: "draft".to_owned(), tone: StatusTone::None } }
                                        }
                                        if signed_in {
                                            ConfirmButton {
                                                label: "Delete".to_owned(),
                                                class: "blob-icon-btn danger".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c2.clone();
                                                    let rname = rn.clone();
                                                    let tg = tag_del.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_release(&client, &rname, &tg).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                            }
                                        }
                                    }
                                    div { class: "mute", style: "font-size:var(--site-font-tiny);margin-bottom:var(--s3)",
                                        "by {rel.author} · released {rel_time(&rel.published_at)}"
                                    }
                                    if let Some(html) = &rel.body_html {
                                        div { class: "prose", dangerous_inner_html: "{html}" }
                                    } else {
                                        div { class: "prose",
                                            if rel.body.is_empty() { "No release notes." } else { "{rel.body}" }
                                        }
                                    }
                                    details { class: "release-assets-box", open: true,
                                        summary { class: "release-assets-sum",
                                            Icon { name: "chevron-right".to_owned(), size: 13 }
                                            span { "Assets" }
                                            span { class: "tab-count", "{total_assets}" }
                                        }
                                        div { class: "gbox", style: "margin-top:8px",
                                            for a in &rel.assets {
                                                div { class: "gbox-row",
                                                    a { class: "inline-actions", style: "gap:7px", href: "{a.download_url}",
                                                        Icon { name: "download".to_owned(), size: 14 }
                                                        span { class: "mono", "{a.name}" }
                                                    }
                                                    span { class: "mute nowrap", style: "font-size:var(--site-font-tiny)", "{format_bytes(a.size_bytes)}" }
                                                }
                                            }
                                            div { class: "gbox-row",
                                                a { class: "inline-actions", style: "gap:7px", href: "{archive_href(&repo.full_name, &rel.tag_name, \"zip\")}",
                                                    Icon { name: "download".to_owned(), size: 14 }
                                                    span { "Source code (ZIP)" }
                                                }
                                                span { class: "mute nowrap", style: "font-size:var(--site-font-tiny)", "archive" }
                                            }
                                            div { class: "gbox-row",
                                                a { class: "inline-actions", style: "gap:7px", href: "{archive_href(&repo.full_name, &rel.tag_name, \"tar.gz\")}",
                                                    Icon { name: "download".to_owned(), size: 14 }
                                                    span { "Source code (TAR.GZ)" }
                                                }
                                                span { class: "mute nowrap", style: "font-size:var(--site-font-tiny)", "archive" }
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

// ---------------------------------------------------------------------------
// Wiki / Book View (.repo-book > .repo-book-sidebar + .repo-book-page)
// ---------------------------------------------------------------------------

#[component]
fn WikiSection(
    repo: GitRepoSummary,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let pages = store.read().wiki.data().cloned().unwrap_or_default();
    let mut active_slug = use_signal(String::new);
    let mut show_edit = use_signal(|| false);
    let mut slug_in = use_signal(|| "home".to_owned());
    let mut title_in = use_signal(|| "Home".to_owned());
    let mut content_in = use_signal(String::new);

    let selected = pages
        .iter()
        .find(|p| p.slug == active_slug())
        .or_else(|| pages.first())
        .cloned();

    rsx! {
        div { class: "toolbar",
            span { class: "mute", "{pages.len()} wiki page(s)" }
            if signed_in {
                {
                    let sel_edit = selected.clone();
                    rsx! {
                        button {
                            r#type: "button",
                            class: "gbtn sm primary",
                            onclick: move |_| {
                                if let Some(sel) = &sel_edit {
                                    slug_in.set(sel.slug.clone());
                                    title_in.set(sel.title.clone());
                                    content_in.set(sel.content.clone());
                                }
                                show_edit.set(!show_edit());
                            },
                            Icon { name: "edit".to_owned(), size: 14 }
                            span { "New / Edit Wiki Page" }
                        }
                    }
                }
            }
        }

        if signed_in && show_edit() {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { "Save Wiki Page" }
                    button { r#type: "button", class: "blob-icon-btn", onclick: move |_| show_edit.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "stack",
                        div { class: "fields",
                            label { "slug" }
                            input { placeholder: "home", value: "{slug_in}", oninput: move |e| slug_in.set(e.value()) }
                            label { "title" }
                            input { placeholder: "Home", value: "{title_in}", oninput: move |e| title_in.set(e.value()) }
                        }
                        textarea { rows: 12, placeholder: "Write wiki Markdown…", value: "{content_in}", oninput: move |e| content_in.set(e.value()) }
                        div { class: "actions",
                            {
                                let rn = repo.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let slug = slug_in().trim().to_owned();
                                            let req = SaveWikiReq {
                                                slug: slug.clone(),
                                                title: title_in().trim().to_owned(),
                                                content: content_in(),
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.save_wiki(&client, rname, req).await {
                                                    Ok(r) => {
                                                        active_slug.set(slug);
                                                        show_edit.set(false);
                                                        on_flash.call(Flash::success(r.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Save page"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if pages.is_empty() {
            div { class: "gbox", div { class: "gbox-body empty", "No wiki pages yet." } }
        } else {
            div { class: "repo-book",
                aside { class: "repo-book-sidebar",
                    div { class: "repo-book-name",
                        Icon { name: "book".to_owned(), size: 15 }
                        span { "Wiki Pages" }
                    }
                    nav { class: "repo-book-chapters",
                        ul { class: "repo-book-items",
                            for p in &pages {
                                {
                                    let is_on = selected.as_ref().is_some_and(|s| s.slug == p.slug);
                                    let sl = p.slug.clone();
                                    rsx! {
                                        li {
                                            a {
                                                class: if is_on { "repo-book-row on" } else { "repo-book-row" },
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    active_slug.set(sl.clone());
                                                },
                                                "{p.title}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "repo-book-page",
                    if let Some(sel) = selected {
                        div { class: "gbox",
                            div { class: "gbox-head",
                                span { "{sel.title}" }
                                if signed_in {
                                    {
                                        let rn = repo.full_name.clone();
                                        let sl = sel.slug.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            ConfirmButton {
                                                label: "Delete".to_owned(),
                                                class: "small danger".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let slug = sl.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_wiki(&client, &rname, &slug).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(html) = &sel.html {
                                article { class: "gbox-body repo-book-article prose", dangerous_inner_html: "{html}" }
                            } else {
                                article { class: "gbox-body repo-book-article prose", "{sel.content}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

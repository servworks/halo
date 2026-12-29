//! Repository collaboration views: Issues, Patches, Releases, and Wiki.

use super::workspace::reviews::{ReviewDesk, use_progress};
use super::workspace::viewer_name;
use crate::protocol::{
    BookItem, BranchInfo, CommentIssueReq, CreateIssueReq, CreatePatchReq, CreateReleaseLinkReq,
    CreateReleaseReq, EditCommentReq, EditIssueReq, EditPatchReq, EditReleaseReq, GitIssue,
    GitPatch, GitRepoSummary, IssueComment, LabelItemReq, MAX_ATTACHMENT_BYTES, MarkdownPreviewReq,
    MergePatchReq, PatchReadiness, PatchReview, ReactReq, RepoTab, RepoTemplate, RepoTemplates,
    RevertPatchReq, ReviewPatchReq, ReviewerSuggestion, SaveFileReq, SaveWikiReq, SetLockReq,
    SetMilestoneReq, SetPinReq, SetStateReq, StackMergeReq, StackRestackReq, TransferIssueReq,
    TriggerCiReq, UpdateIssueMetaReq, UpdatePatchBranchReq, UpdatePatchReq, UploadAttachmentReq,
    WikiHistoryResponse, attachment_markdown_snippet, encode_base64, guess_attachment_content_type,
};
use crate::state::{LoadState, VecoStore};
use crate::web::{
    BookKeyNav, archive_href, fmt_when, mini_avatar, rel_time, render_diff_table,
    render_diff_table_interactive, render_jj_badges, rss_href, short_rid,
};
use dioxus::html::HasFileData;
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::{BTreeMap, BTreeSet};

const REACTION_EMOJIS: &[(&str, &str)] = &[
    ("+1", "👍"),
    ("-1", "👎"),
    ("laugh", "😄"),
    ("hooray", "🎉"),
    ("confused", "😕"),
    ("heart", "❤️"),
    ("rocket", "🚀"),
    ("eyes", "👀"),
];

fn append_markdown_snippet(mut target: Signal<String>, snippet: &str) {
    let mut current = target.write();
    if !current.is_empty() && !current.ends_with('\n') {
        current.push('\n');
    }
    current.push_str(snippet);
    current.push('\n');
}

struct AttachmentPayload {
    filename: String,
    bytes: Vec<u8>,
    content_type: Option<String>,
}

async fn upload_attachment_bytes(
    client: &BrowserTransport,
    repo: &str,
    payload: AttachmentPayload,
    value: Signal<String>,
    mut uploading: Signal<u32>,
    on_flash: EventHandler<Flash>,
) {
    if payload.bytes.is_empty() {
        on_flash.call(Flash::error(format!(
            "Attachment '{}' is empty",
            payload.filename
        )));
        return;
    }
    if payload.bytes.len() > MAX_ATTACHMENT_BYTES {
        on_flash.call(Flash::error(format!(
            "'{}' exceeds the {} attachment limit",
            payload.filename,
            format_bytes(MAX_ATTACHMENT_BYTES as u64)
        )));
        return;
    }
    uploading.set(uploading() + 1);
    let ct = payload
        .content_type
        .filter(|s| !s.trim().is_empty())
        .or_else(|| guess_attachment_content_type(&payload.filename));
    let req = UploadAttachmentReq {
        filename: payload.filename,
        content_base64: encode_base64(&payload.bytes),
        content_type: ct,
    };
    match VecoStore::upload_attachment(client, repo, &req).await {
        Ok(meta) => {
            let snippet = attachment_markdown_snippet(&meta);
            append_markdown_snippet(value, &snippet);
            on_flash.call(Flash::success(format!("Attached {}", meta.filename)));
        }
        Err(e) => on_flash.call(Flash::error(e.message)),
    }
    uploading.set(uploading().saturating_sub(1));
}

#[component]
fn MarkdownAttachmentEditor(
    repo: String,
    mut value: Signal<String>,
    placeholder: String,
    #[props(default)] rows: Option<u32>,
    #[props(default)] textarea_class: String,
    transport: BrowserTransport,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut drag_depth = use_signal(|| 0i32);
    let mut picker_gen = use_signal(|| 0u64);
    let uploading = use_signal(|| 0u32);
    let repo_drop = repo.clone();
    let repo_paste = repo.clone();
    let repo_pick = repo.clone();
    let tr_drop = transport.clone();
    let tr_paste = transport.clone();
    let tr_pick = transport.clone();

    rsx! {
        div {
            class: if drag_depth() > 0 { "md-attach-wrap drag-over" } else { "md-attach-wrap" },
            ondragenter: move |ev| {
                ev.prevent_default();
                drag_depth.set(drag_depth() + 1);
            },
            ondragover: move |ev| {
                ev.prevent_default();
                if drag_depth() <= 0 {
                    drag_depth.set(1);
                }
            },
            ondragleave: move |_| {
                drag_depth.set((drag_depth() - 1).max(0));
            },
            ondrop: move |ev| {
                ev.prevent_default();
                drag_depth.set(0);
                let files = ev.files();
                for file in files {
                    let fname = file.name();
                    if file.size() > MAX_ATTACHMENT_BYTES as u64 {
                        on_flash.call(Flash::error(format!(
                            "'{fname}' exceeds the {} attachment limit",
                            format_bytes(MAX_ATTACHMENT_BYTES as u64)
                        )));
                        continue;
                    }
                    let ct = file.content_type();
                    let client = tr_drop.clone();
                    let rname = repo_drop.clone();
                    spawn(async move {
                        match file.read_bytes().await {
                            Ok(bytes) => {
                                upload_attachment_bytes(
                                    &client,
                                    &rname,
                                    AttachmentPayload {
                                        filename: fname,
                                        bytes: bytes.to_vec(),
                                        content_type: ct,
                                    },
                                    value,
                                    uploading,
                                    on_flash,
                                )
                                .await;
                            }
                            Err(_) => on_flash.call(Flash::error(format!("Failed to read {fname}"))),
                        }
                    });
                }
            },
            textarea {
                rows: rows.map(|r| r.to_string()),
                class: "{textarea_class}",
                placeholder: "{placeholder}",
                value: "{value}",
                oninput: move |e| value.set(e.value()),
                onpaste: move |ev| {
                    use dioxus::web::WebEventExt;
                    use wasm_bindgen::JsCast;
                    if let Some(raw_ev) = ev.try_as_web_event()
                        && let Some(clip) = raw_ev.dyn_ref::<web_sys::ClipboardEvent>()
                        && let Some(dt) = clip.clipboard_data()
                        && let Some(files) = dt.files()
                        && files.length() > 0
                    {
                        ev.prevent_default();
                        for idx in 0..files.length() {
                            if let Some(file) = files.get(idx) {
                                let raw_name = file.name();
                                let ct = {
                                    let t = file.type_();
                                    (!t.is_empty()).then_some(t)
                                };
                                let fname = if raw_name.trim().is_empty() {
                                    match ct.as_deref() {
                                        Some("image/png") => "pasted-image.png".to_owned(),
                                        Some("image/jpeg") => "pasted-image.jpg".to_owned(),
                                        Some("image/webp") => "pasted-image.webp".to_owned(),
                                        Some("image/gif") => "pasted-image.gif".to_owned(),
                                        _ => "pasted-file.bin".to_owned(),
                                    }
                                } else {
                                    raw_name
                                };
                                if file.size() > MAX_ATTACHMENT_BYTES as f64 {
                                    on_flash.call(Flash::error(format!(
                                        "'{fname}' exceeds the {} attachment limit",
                                        format_bytes(MAX_ATTACHMENT_BYTES as u64)
                                    )));
                                    continue;
                                }
                                let client = tr_paste.clone();
                                let rname = repo_paste.clone();
                                spawn(async move {
                                    match wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
                                        Ok(buf) => {
                                            let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                                            upload_attachment_bytes(
                                                &client,
                                                &rname,
                                                AttachmentPayload {
                                                    filename: fname,
                                                    bytes,
                                                    content_type: ct,
                                                },
                                                value,
                                                uploading,
                                                on_flash,
                                            )
                                            .await;
                                        }
                                        Err(_) => on_flash.call(Flash::error("Failed to read pasted file")),
                                    }
                                });
                            }
                        }
                    }
                },
            }
            div { class: "md-attach-bar",
                label { class: "md-attach-btn",
                    Icon { name: "upload".to_owned(), size: 13 }
                    span {
                        if uploading() > 0 {
                            "Uploading…"
                        } else {
                            "Attach file"
                        }
                    }
                    for pk in [picker_gen()] {
                        {
                            let tr_cur = tr_pick.clone();
                            let repo_cur = repo_pick.clone();
                            rsx! {
                                input {
                                    key: "{pk}",
                                    r#type: "file",
                                    multiple: true,
                                    style: "display:none",
                                    onchange: move |ev| {
                                        let files = ev.files();
                                        picker_gen.set(picker_gen() + 1);
                                        for file in files {
                                            let fname = file.name();
                                            if file.size() > MAX_ATTACHMENT_BYTES as u64 {
                                                on_flash.call(Flash::error(format!(
                                                    "'{fname}' exceeds the {} attachment limit",
                                                    format_bytes(MAX_ATTACHMENT_BYTES as u64)
                                                )));
                                                continue;
                                            }
                                            let ct = file.content_type();
                                            let client = tr_cur.clone();
                                            let rname = repo_cur.clone();
                                            spawn(async move {
                                                match file.read_bytes().await {
                                                    Ok(bytes) => {
                                                        upload_attachment_bytes(
                                                            &client,
                                                            &rname,
                                                            AttachmentPayload {
                                                                filename: fname,
                                                                bytes: bytes.to_vec(),
                                                                content_type: ct,
                                                            },
                                                            value,
                                                            uploading,
                                                            on_flash,
                                                        )
                                                        .await;
                                                    }
                                                    Err(_) => on_flash.call(Flash::error(format!("Failed to read {fname}"))),
                                                }
                                            });
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
                span { class: "md-attach-hint mute",
                    "Drop, paste, or pick files (up to 10 MiB) to insert Markdown links"
                }
            }
        }
    }
}

#[component]
fn ReactionBar(
    reactions: BTreeMap<String, Vec<String>>,
    viewer: String,
    signed_in: bool,
    on_toggle: EventHandler<(String, bool)>,
) -> Element {
    let mut picker_open = use_signal(|| false);
    let has_any = REACTION_EMOJIS
        .iter()
        .any(|(k, _)| reactions.get(*k).is_some_and(|u| !u.is_empty()));
    if !has_any && !signed_in {
        return rsx! {};
    }
    rsx! {
        div { class: "reaction-bar",
            for (key, glyph) in REACTION_EMOJIS {
                if let Some(users) = reactions.get(*key).filter(|u| !u.is_empty()) {
                    {
                        let k = (*key).to_owned();
                        let reacted = !viewer.is_empty()
                            && users.iter().any(|u| u.eq_ignore_ascii_case(&viewer));
                        let tip = format!("{key}: {}", users.join(", "));
                        rsx! {
                            button {
                                r#type: "button",
                                class: if reacted { "reaction-pill on" } else { "reaction-pill" },
                                disabled: !signed_in,
                                title: "{tip}",
                                onclick: move |_| on_toggle.call((k.clone(), !reacted)),
                                span { "{glyph}" }
                                span { class: "reaction-count", "{users.len()}" }
                            }
                        }
                    }
                }
            }
            if signed_in {
                div { class: "reaction-picker-wrap",
                    button {
                        r#type: "button",
                        class: "reaction-pill reaction-add-btn",
                        title: "Add reaction",
                        onclick: move |_| picker_open.set(!picker_open()),
                        "+ ☺"
                    }
                    if picker_open() {
                        div { class: "reaction-menu",
                            for (key, glyph) in REACTION_EMOJIS {
                                {
                                    let k = (*key).to_owned();
                                    let reacted = !viewer.is_empty()
                                        && reactions.get(*key).is_some_and(|u| {
                                            u.iter().any(|x| x.eq_ignore_ascii_case(&viewer))
                                        });
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if reacted { "reaction-choice on" } else { "reaction-choice" },
                                            title: "{key}",
                                            onclick: move |_| {
                                                picker_open.set(false);
                                                on_toggle.call((k.clone(), !reacted));
                                            },
                                            "{glyph}"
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
fn TemplatePicker(
    kind: &'static str,
    templates: Vec<RepoTemplate>,
    selected_path: String,
    on_pick: EventHandler<Option<RepoTemplate>>,
) -> Element {
    if templates.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "template-picker",
            div { class: "mute", style: "font-size:var(--site-font-tiny);margin-bottom:6px",
                "Templates ({templates.len()}) — pick one to pre-fill {kind}:"
            }
            div { class: "template-grid",
                for tpl in templates {
                    {
                        let is_sel = !tpl.path.is_empty() && selected_path == tpl.path;
                        let picked = tpl.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: if is_sel { "template-card on" } else { "template-card" },
                                onclick: move |_| on_pick.call(Some(picked.clone())),
                                div { class: "template-card-title", "{tpl.name}" }
                                if !tpl.about.is_empty() {
                                    div { class: "template-card-about", "{tpl.about}" }
                                }
                                if !tpl.labels.is_empty() {
                                    div { class: "tag-list", style: "margin-top:4px",
                                        for l in &tpl.labels {
                                            Badge { label: l.clone(), tone: StatusTone::None }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !selected_path.is_empty() {
                    button {
                        r#type: "button",
                        class: "template-card",
                        onclick: move |_| on_pick.call(None),
                        div { class: "template-card-title", "Blank {kind}" }
                        div { class: "template-card-about", "Clear template fields" }
                    }
                }
            }
        }
    }
}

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
    let mut templates = use_signal(RepoTemplates::default);
    let mut loaded_tpl_key = use_signal(|| None::<String>);
    let mut selected_tpl = use_signal(String::new);

    {
        let rn_tpl = repo.full_name.clone();
        let tr_tpl = transport.clone();
        use_effect(move || {
            if !show_new() {
                return;
            }
            let git_ref = store.read().active_ref.clone();
            let key = format!("{rn_tpl}:{}", git_ref.as_deref().unwrap_or_default());
            if loaded_tpl_key.peek().as_deref() == Some(key.as_str()) {
                return;
            }
            let client = tr_tpl.clone();
            let rname = rn_tpl.clone();
            spawn(async move {
                if let Ok(t) =
                    VecoStore::fetch_repo_templates(&client, &rname, git_ref.as_deref()).await
                {
                    let cur_ref = store.peek().active_ref.clone();
                    let cur_key = format!("{rname}:{}", cur_ref.as_deref().unwrap_or_default());
                    if cur_key == key {
                        templates.set(t);
                        loaded_tpl_key.set(Some(key));
                    }
                }
            });
        });
    }

    let current = store.read().clone();
    let issues = current.issues.data().cloned().unwrap_or_default();

    if let Some(num) = current.active_issue_num
        && let Some(issue) = issues.iter().find(|i| i.number == num).cloned()
    {
        return rsx! {
            for item in [issue] {
                IssueDetailView {
                    key: "{repo.full_name}:{item.number}",
                    repo: repo.clone(),
                    issue: item,
                    signed_in,
                    transport: transport.clone(),
                    store,
                    on_flash,
                }
            }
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
            halo_plugin::kit::FilterField {
                    placeholder: "Search…",
                    value: "{query}",
                    on_filter: move |value| query.set(value),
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
                        TemplatePicker {
                            kind: "issue",
                            templates: templates.read().issue_templates.clone(),
                            selected_path: selected_tpl(),
                            on_pick: move |opt: Option<RepoTemplate>| {
                                if let Some(tpl) = opt {
                                    selected_tpl.set(tpl.path);
                                    if !tpl.title.is_empty() {
                                        new_title.set(tpl.title);
                                    }
                                    new_body.set(tpl.body);
                                    new_labels.set(tpl.labels.join(", "));
                                } else {
                                    selected_tpl.set(String::new());
                                    new_title.set(String::new());
                                    new_body.set(String::new());
                                    new_labels.set(String::new());
                                }
                            },
                        }
                        div { class: "fields",
                            label { "title" }
                            input { placeholder: "Short summary of the issue", value: "{new_title}", oninput: move |e| new_title.set(e.value()) }
                            label { "labels" }
                            input { placeholder: "bug, enhancement", value: "{new_labels}", oninput: move |e| new_labels.set(e.value()) }
                        }
                        MarkdownAttachmentEditor {
                            repo: repo.full_name.clone(),
                            value: new_body,
                            placeholder: "Describe the issue in Markdown…".to_owned(),
                            transport: transport.clone(),
                            on_flash,
                        }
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
                                                        selected_tpl.set(String::new());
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
                            div { class: "issue-row open-row",
                                span { class: if is_open { "issue-icon open" } else { "issue-icon closed" },
                                    Icon { name: if is_open { "issue".to_owned() } else { "issue-closed".to_owned() }, size: 16 }
                                }
                                div { class: "issue-main",
                                    div { class: "issue-title-line",
                                        a {
                                            class: "issue-title row-target",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                store.write().active_issue_num = Some(num);
                                            },
                                            "{issue.title}"
                                        }
                                        span { class: "mute", "#{issue.number}" }
                                        if issue.pinned || issue.locked || issue.milestone.is_some() || !issue.labels.is_empty() {
                                            span { class: "tag-list",
                                                if issue.pinned {
                                                    Badge { label: "pinned".to_owned(), tone: StatusTone::Ok }
                                                }
                                                if issue.locked {
                                                    Badge { label: "locked".to_owned(), tone: StatusTone::Warn }
                                                }
                                                if let Some(ms) = &issue.milestone {
                                                    Badge { label: format!("milestone: {ms}"), tone: StatusTone::None }
                                                }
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
    let mut editing_issue = use_signal(|| false);
    let mut edit_title = use_signal(|| issue.title.clone());
    let mut edit_body = use_signal(|| issue.body.clone());
    let mut milestone_sel = use_signal(|| issue.milestone.clone().unwrap_or_default());
    let mut close_reason = use_signal(String::new);
    let mut editing_comment_id = use_signal(|| None::<String>);
    let mut editing_comment_body = use_signal(String::new);
    let mut transfer_dst = use_signal(String::new);
    let issue_sync = (
        issue.title.clone(),
        issue.body.clone(),
        issue.labels.clone(),
        issue.assignees.clone(),
        issue.milestone.clone(),
    );
    use_effect(use_reactive((&issue_sync,), move |(next,)| {
        let (t, b, lbls, assgns, ms) = next;
        if !*editing_issue.peek() {
            edit_title.set(t);
            edit_body.set(b);
        }
        labels_input.set(lbls.join(", "));
        assignees_input.set(assgns.join(", "));
        milestone_sel.set(ms.unwrap_or_default());
    }));
    let is_open = issue.state == "open";
    let viewer = viewer_name();
    let issue_id = if issue.id.is_empty() {
        issue.number.to_string()
    } else {
        issue.id.clone()
    };
    let other_repos: Vec<String> = store
        .read()
        .overview
        .data()
        .map(|o| {
            o.repos
                .iter()
                .filter(|r| r.full_name != repo.full_name)
                .map(|r| r.full_name.clone())
                .collect()
        })
        .unwrap_or_default();

    rsx! {
        div { class: "detail-head", style: "margin-bottom:var(--s4)",
            div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap",
                h2 {
                    "{issue.title} "
                    span { class: "mute", "#{issue.number}" }
                }
                div { class: "inline-actions", style: "gap:6px",
                    if signed_in {
                        button {
                            r#type: "button",
                            class: "gbtn sm",
                            onclick: {
                                let cur_t = issue.title.clone();
                                let cur_b = issue.body.clone();
                                move |_| {
                                    if !editing_issue() {
                                        edit_title.set(cur_t.clone());
                                        edit_body.set(cur_b.clone());
                                    }
                                    editing_issue.set(!editing_issue());
                                }
                            },
                            Icon { name: "edit".to_owned(), size: 13 }
                            span { "Edit" }
                        }
                    }
                    button {
                        r#type: "button",
                        class: "gbtn sm ghost",
                        onclick: move |_| store.write().active_issue_num = None,
                        "← All Issues"
                    }
                }
            }
            div { class: "inline-actions mute", style: "flex-wrap:wrap;gap:6px",
                Badge {
                    label: issue.state.clone(),
                    tone: if is_open { StatusTone::Ok } else { StatusTone::None },
                }
                if let Some(reason) = &issue.close_reason {
                    Badge { label: reason.clone(), tone: StatusTone::None }
                }
                if issue.pinned {
                    Badge { label: "pinned".to_owned(), tone: StatusTone::Ok }
                }
                if issue.locked {
                    Badge { label: "locked".to_owned(), tone: StatusTone::Warn }
                }
                if let Some(ms) = &issue.milestone {
                    Badge { label: format!("milestone: {ms}"), tone: StatusTone::None }
                }
                span {
                    b { "{issue.author}" }
                    " opened this issue {rel_time(&issue.created_at)} · {issue.comments.len()} comment(s)"
                }
            }
        }

        if signed_in && editing_issue() {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { "Edit Issue" }
                    button { r#type: "button", class: "blob-icon-btn", onclick: move |_| editing_issue.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "stack",
                        div { class: "fields",
                            label { "title" }
                            input { value: "{edit_title}", oninput: move |e| edit_title.set(e.value()) }
                        }
                        textarea {
                            placeholder: "Issue description in Markdown…",
                            value: "{edit_body}",
                            oninput: move |e| edit_body.set(e.value()),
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
                                            let title_v = edit_title().trim().to_owned();
                                            if title_v.is_empty() {
                                                on_flash.call(Flash::error("Issue title cannot be empty"));
                                                return;
                                            }
                                            let req = EditIssueReq {
                                                id: iid.clone(),
                                                title: Some(title_v),
                                                body: Some(edit_body()),
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.edit_issue(&client, &rname, req).await {
                                                    Ok(r) => {
                                                        editing_issue.set(false);
                                                        on_flash.call(Flash::success(r.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Save changes"
                                    }
                                }
                            }
                            button {
                                r#type: "button",
                                class: "ghost",
                                onclick: move |_| editing_issue.set(false),
                                "Cancel"
                            }
                        }
                    }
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
                        {
                            let rn_r = repo.full_name.clone();
                            let iid_r = issue_id.clone();
                            let tr_r = transport.clone();
                            rsx! {
                                ReactionBar {
                                    reactions: issue.reactions.clone(),
                                    viewer: viewer.clone(),
                                    signed_in,
                                    on_toggle: move |(emoji, add): (String, bool)| {
                                        let client = tr_r.clone();
                                        let rname = rn_r.clone();
                                        let iid = iid_r.clone();
                                        spawn(async move {
                                            match VecoStore::post_react_issue(
                                                &client,
                                                &rname,
                                                &iid,
                                                &ReactReq {
                                                    comment_id: None,
                                                    emoji,
                                                    add,
                                                },
                                            )
                                            .await
                                            {
                                                Ok(updated) => {
                                                    let mut live = store.write();
                                                    if live
                                                        .active_repo
                                                        .as_ref()
                                                        .is_some_and(|r| r.full_name == rname)
                                                    {
                                                        live.apply_issue_update(updated);
                                                    }
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                        });
                                    },
                                }
                            }
                        }
                    }

                    for c in &issue.comments {
                        {
                            let cid = c.id.clone();
                            let cid_edit = c.id.clone();
                            let cid_save = c.id.clone();
                            let cid_del = c.id.clone();
                            let cbody_init = c.body.clone();
                            let is_editing_this =
                                !cid.is_empty() && editing_comment_id().as_deref() == Some(cid.as_str());
                            let rn_save = repo.full_name.clone();
                            let rn_del = repo.full_name.clone();
                            let iid_save = issue_id.clone();
                            let iid_del = issue_id.clone();
                            let tr_save = transport.clone();
                            let tr_del = transport.clone();
                            rsx! {
                                div { class: "tcard",
                                    div { class: "th",
                                        span { class: "inline-actions",
                                            b { "{c.author}" }
                                            span { class: "mute", title: "{fmt_when(&c.created_at)}", "commented {rel_time(&c.created_at)}" }
                                            if c.edited_at.is_some() {
                                                span { class: "mute", "(edited)" }
                                            }
                                        }
                                        if signed_in && !cid.is_empty() {
                                            div { class: "inline-actions", style: "gap:4px",
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm ghost",
                                                    onclick: move |_| {
                                                        editing_comment_body.set(cbody_init.clone());
                                                        editing_comment_id.set(Some(cid_edit.clone()));
                                                    },
                                                    "Edit"
                                                }
                                                ConfirmButton {
                                                    label: "Delete".to_owned(),
                                                    class: "small danger".to_owned(),
                                                    on_confirm: move |_| {
                                                        let client = tr_del.clone();
                                                        let rname = rn_del.clone();
                                                        let req = EditCommentReq {
                                                            id: iid_del.clone(),
                                                            comment_id: cid_del.clone(),
                                                            body: None,
                                                        };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.edit_issue_comment(&client, &rname, req).await {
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
                                    if is_editing_this {
                                        div { class: "tb",
                                            div { class: "stack",
                                                textarea {
                                                    value: "{editing_comment_body}",
                                                    oninput: move |e| editing_comment_body.set(e.value()),
                                                }
                                                div { class: "actions",
                                                    button {
                                                        r#type: "button",
                                                        class: "small",
                                                        onclick: move |_| {
                                                            let text = editing_comment_body().trim().to_owned();
                                                            if text.is_empty() {
                                                                return;
                                                            }
                                                            let client = tr_save.clone();
                                                            let rname = rn_save.clone();
                                                            let req = EditCommentReq {
                                                                id: iid_save.clone(),
                                                                comment_id: cid_save.clone(),
                                                                body: Some(text),
                                                            };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.edit_issue_comment(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        editing_comment_id.set(None);
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Save"
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "small ghost",
                                                        onclick: move |_| editing_comment_id.set(None),
                                                        "Cancel"
                                                    }
                                                }
                                            }
                                        }
                                    } else if let Some(html) = &c.body_html {
                                        div { class: "tb prose", dangerous_inner_html: "{html}" }
                                    } else {
                                        div { class: "tb prose", "{c.body}" }
                                    }
                                    if !cid.is_empty() {
                                        {
                                            let rn_cr = repo.full_name.clone();
                                            let iid_cr = issue_id.clone();
                                            let cid_cr = cid.clone();
                                            let tr_cr = transport.clone();
                                            rsx! {
                                                ReactionBar {
                                                    reactions: c.reactions.clone(),
                                                    viewer: viewer.clone(),
                                                    signed_in,
                                                    on_toggle: move |(emoji, add): (String, bool)| {
                                                        let client = tr_cr.clone();
                                                        let rname = rn_cr.clone();
                                                        let iid = iid_cr.clone();
                                                        let comment_id = cid_cr.clone();
                                                        spawn(async move {
                                                            match VecoStore::post_react_issue(
                                                                &client,
                                                                &rname,
                                                                &iid,
                                                                &ReactReq {
                                                                    comment_id: Some(comment_id),
                                                                    emoji,
                                                                    add,
                                                                },
                                                            )
                                                            .await
                                                            {
                                                                Ok(updated) => {
                                                                    let mut live = store.write();
                                                                    if live
                                                                        .active_repo
                                                                        .as_ref()
                                                                        .is_some_and(|r| r.full_name == rname)
                                                                    {
                                                                        live.apply_issue_update(updated);
                                                                    }
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                        });
                                                    },
                                                }
                                            }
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
                            span { "Add comment" }
                            span { class: "mute", style: "font-weight:400;font-size:var(--site-font-tiny)", "Markdown supported" }
                        }
                        div { class: "gbox-body",
                            div { class: "stack",
                                MarkdownAttachmentEditor {
                                    repo: repo.full_name.clone(),
                                    value: comment_body,
                                    placeholder: "Leave a comment in Markdown…".to_owned(),
                                    transport: transport.clone(),
                                    on_flash,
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
                                    if is_open {
                                        select {
                                            aria_label: "Close reason",
                                            value: "{close_reason}",
                                            onchange: move |e| close_reason.set(e.value()),
                                            option { value: "", "Reason: completed" }
                                            option { value: "completed", "Completed" }
                                            option { value: "not_planned", "Not planned" }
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
                                                    let reason = if is_open {
                                                        Some(close_reason().trim().to_owned())
                                                            .filter(|s| !s.is_empty())
                                                    } else {
                                                        None
                                                    };
                                                    let req = SetStateReq {
                                                        id: iid.clone(),
                                                        state: next_state.to_owned(),
                                                        reason,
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
                                                        body: None,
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
                                                        body: None,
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

                div { class: "gbox",
                    div { class: "gbox-head",
                        span { class: "inline-actions", Icon { name: "milestone".to_owned(), size: 15 } span { "Milestone" } }
                    }
                    div { class: "gbox-body",
                        if let Some(ms) = &issue.milestone {
                            Badge { label: ms.clone(), tone: StatusTone::None }
                        } else {
                            span { class: "mute", "No milestone" }
                        }
                        if signed_in {
                            details { class: "inline-meta-edit",
                                summary { Icon { name: "edit".to_owned(), size: 12 } span { "Set" } }
                                div { class: "stack meta-form",
                                    select {
                                        value: "{milestone_sel}",
                                        onchange: move |e| milestone_sel.set(e.value()),
                                        option { value: "", "No milestone" }
                                        for m in &repo.milestones {
                                            option { value: "{m.title}", "{m.title}" }
                                        }
                                    }
                                    {
                                        let rn = repo.full_name.clone();
                                        let iid = issue_id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "small",
                                                onclick: move |_| {
                                                    let ms = Some(milestone_sel().trim().to_owned())
                                                        .filter(|s| !s.is_empty());
                                                    let req = SetMilestoneReq {
                                                        id: iid.clone(),
                                                        milestone: ms,
                                                    };
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.set_issue_milestone(&client, &rname, req).await {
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

                if signed_in {
                    div { class: "gbox",
                        div { class: "gbox-head",
                            span { class: "inline-actions", Icon { name: "lock".to_owned(), size: 14 } span { "Moderation" } }
                        }
                        div { class: "gbox-body",
                            div { class: "stack", style: "gap:6px",
                                {
                                    let rn = repo.full_name.clone();
                                    let iid = issue_id.clone();
                                    let next_pin = !issue.pinned;
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                let req = SetPinReq { id: iid.clone(), pinned: next_pin };
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.set_issue_pin(&client, &rname, req).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            if issue.pinned { "Unpin issue" } else { "Pin issue" }
                                        }
                                    }
                                }
                                {
                                    let rn = repo.full_name.clone();
                                    let iid = issue_id.clone();
                                    let next_lock = !issue.locked;
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                let req = SetLockReq { id: iid.clone(), locked: next_lock };
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.set_issue_lock(&client, &rname, req).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            if issue.locked { "Unlock conversation" } else { "Lock conversation" }
                                        }
                                    }
                                }
                                details { class: "inline-meta-edit",
                                    summary { span { "Transfer issue" } }
                                    div { class: "stack meta-form",
                                        if other_repos.is_empty() {
                                            input {
                                                placeholder: "owner/repo",
                                                value: "{transfer_dst}",
                                                oninput: move |e| transfer_dst.set(e.value()),
                                            }
                                        } else {
                                            select {
                                                value: "{transfer_dst}",
                                                onchange: move |e| transfer_dst.set(e.value()),
                                                option { value: "", "Select repository…" }
                                                for r in &other_repos {
                                                    option { value: "{r}", "{r}" }
                                                }
                                            }
                                        }
                                        {
                                            let rn = repo.full_name.clone();
                                            let iid = issue_id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "small",
                                                    onclick: move |_| {
                                                        let dst = transfer_dst().trim().to_owned();
                                                        if dst.is_empty() {
                                                            on_flash.call(Flash::error("Destination repository is required"));
                                                            return;
                                                        }
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        let req = TransferIssueReq { id: iid.clone(), dst };
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.transfer_issue(&client, &rname, req).await {
                                                                Ok(r) => {
                                                                    transfer_dst.set(String::new());
                                                                    on_flash.call(Flash::success(r.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Transfer"
                                                }
                                            }
                                        }
                                    }
                                }
                                {
                                    let rn = repo.full_name.clone();
                                    let iid = issue_id.clone();
                                    let c = transport.clone();
                                    rsx! {
                                        ConfirmButton {
                                            label: "Delete issue".to_owned(),
                                            class: "small danger".to_owned(),
                                            on_confirm: move |_| {
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                let id = iid.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_issue(&client, &rname, &id).await {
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
                    }
                }

                if !repo.private && repo.radicle_published && let Some(rid) = &repo.radicle_rid {
                    div { class: "gbox",
                        div { class: "gbox-head",
                            span { class: "inline-actions", Icon { name: "radicle".to_owned(), size: 15 } span { "Radicle Bridge" } }
                        }
                        div { class: "gbox-body",
                            dl { class: "kv",
                                dt { "RID" } dd { code { title: "{rid}", "{short_rid(rid)}" } }
                                dt { "Issue COB" } dd { code { "{issue_id}" } }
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
    let mut np_labels = use_signal(String::new);
    let mut np_draft = use_signal(|| false);
    let mut np_body = use_signal(String::new);
    let mut cross_fork = use_signal(|| false);
    let mut saved_np_head = use_signal(String::new);
    let mut forks_list = use_signal(Vec::<GitRepoSummary>::new);
    let mut forks_loaded = use_signal(|| false);
    let mut forks_loading = use_signal(|| false);
    let mut selected_fork = use_signal(String::new);
    let mut fork_branches = use_signal(Vec::<BranchInfo>::new);
    let mut fork_branches_loading = use_signal(|| false);
    let mut templates = use_signal(RepoTemplates::default);
    let mut loaded_tpl_key = use_signal(|| None::<String>);
    let mut selected_tpl = use_signal(String::new);

    {
        let rn_tpl = repo.full_name.clone();
        let tr_tpl = transport.clone();
        use_effect(move || {
            if !show_new() {
                return;
            }
            let git_ref = store.read().active_ref.clone();
            let key = format!("{rn_tpl}:{}", git_ref.as_deref().unwrap_or_default());
            if loaded_tpl_key.peek().as_deref() == Some(key.as_str()) {
                return;
            }
            let client = tr_tpl.clone();
            let rname = rn_tpl.clone();
            spawn(async move {
                if let Ok(t) =
                    VecoStore::fetch_repo_templates(&client, &rname, git_ref.as_deref()).await
                {
                    let cur_ref = store.peek().active_ref.clone();
                    let cur_key = format!("{rname}:{}", cur_ref.as_deref().unwrap_or_default());
                    if cur_key == key {
                        templates.set(t);
                        loaded_tpl_key.set(Some(key));
                    }
                }
            });
        });
    }

    {
        let rn_fk = repo.full_name.clone();
        let tr_fk = transport.clone();
        use_effect(move || {
            if !show_new() || !cross_fork() || *forks_loaded.peek() {
                return;
            }
            forks_loading.set(true);
            let client = tr_fk.clone();
            let rname = rn_fk.clone();
            spawn(async move {
                match VecoStore::fetch_repo_forks(&client, &rname).await {
                    Ok(items) => {
                        if selected_fork.peek().is_empty()
                            && let Some(first) = items.first()
                        {
                            selected_fork.set(first.full_name.clone());
                        }
                        forks_list.set(items);
                        forks_loaded.set(true);
                    }
                    Err(e) => on_flash.call(Flash::error(e.message)),
                }
                forks_loading.set(false);
            });
        });
    }

    {
        let tr_fb = transport.clone();
        use_effect(move || {
            if !show_new() || !cross_fork() {
                fork_branches_loading.set(false);
                return;
            }
            let fk = selected_fork().trim().to_owned();
            fork_branches.set(Vec::new());
            if fk.is_empty() || !fk.contains('/') {
                fork_branches_loading.set(false);
                return;
            }
            fork_branches_loading.set(true);
            let client = tr_fb.clone();
            spawn(async move {
                let res = VecoStore::fetch_repo_branches(&client, &fk).await;
                if selected_fork.peek().trim() != fk {
                    return;
                }
                if let Ok(brs) = res {
                    if let Some(def) = brs.iter().find(|b| b.is_default).or_else(|| brs.first()) {
                        np_head.set(def.name.clone());
                    }
                    fork_branches.set(brs);
                }
                fork_branches_loading.set(false);
            });
        });
    }

    let current = store.read().clone();
    let patches = current.patches.data().cloned().unwrap_or_default();

    if let Some(num) = current.active_patch_num
        && let Some(patch) = patches.iter().find(|p| p.number == num).cloned()
    {
        return rsx! {
            for item in [patch]{PatchDetailView { key:"{repo.full_name}:{item.number}",repo:repo.clone(), patch:item, signed_in, transport:transport.clone(), store, on_flash }}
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
    let open_n = matched
        .iter()
        .filter(|p| p.state == "open" || p.state == "draft")
        .count();
    let merged_n = matched.iter().filter(|p| p.state == "merged").count();
    let closed_n = matched.iter().filter(|p| p.state == "closed").count();
    let shown: Vec<GitPatch> = matched
        .into_iter()
        .filter(|p| {
            if state_filter() == "open" {
                p.state == "open" || p.state == "draft"
            } else {
                p.state == state_filter()
            }
        })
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
                        TemplatePicker {
                            kind: "patch",
                            templates: templates.read().patch_templates.clone(),
                            selected_path: selected_tpl(),
                            on_pick: move |opt: Option<RepoTemplate>| {
                                if let Some(tpl) = opt {
                                    selected_tpl.set(tpl.path);
                                    if !tpl.title.is_empty() {
                                        np_title.set(tpl.title);
                                    }
                                    np_body.set(tpl.body);
                                    np_labels.set(tpl.labels.join(", "));
                                } else {
                                    selected_tpl.set(String::new());
                                    np_title.set(String::new());
                                    np_body.set(String::new());
                                    np_labels.set(String::new());
                                }
                            },
                        }
                        div { class: "inline-actions", style: "gap:12px;flex-wrap:wrap",
                            label { class: "inline-actions", style: "gap:6px;font-size:var(--site-font-small)",
                                input {
                                    r#type: "checkbox",
                                    checked: cross_fork(),
                                    onchange: move |_| {
                                        let next = !cross_fork();
                                        if next {
                                            saved_np_head.set(np_head());
                                        } else {
                                            fork_branches.set(Vec::new());
                                            fork_branches_loading.set(false);
                                            np_head.set(saved_np_head());
                                        }
                                        cross_fork.set(next);
                                    },
                                }
                                span { "Compare across forks" }
                            }
                            label { class: "inline-actions", style: "gap:6px;font-size:var(--site-font-small)",
                                input {
                                    r#type: "checkbox",
                                    checked: np_draft(),
                                    onchange: move |_| np_draft.set(!np_draft()),
                                }
                                span { "Open as draft" }
                            }
                        }
                        div { class: "fields",
                            label { "title" }
                            input { placeholder: "Patch title", value: "{np_title}", oninput: move |e| np_title.set(e.value()) }
                            if cross_fork() {
                                label { "head fork" }
                                if forks_loading() {
                                    span { class: "mute", "Loading forks…" }
                                } else if forks_list.read().is_empty() {
                                    input {
                                        placeholder: "owner/fork-repo",
                                        value: "{selected_fork}",
                                        oninput: move |e| selected_fork.set(e.value()),
                                    }
                                } else {
                                    select {
                                        value: "{selected_fork}",
                                        onchange: move |e| selected_fork.set(e.value()),
                                        for f in forks_list.read().iter() {
                                            option { value: "{f.full_name}", "{f.full_name}" }
                                        }
                                    }
                                }
                            }
                            label { "head branch" }
                            if cross_fork() && fork_branches_loading() {
                                span { class: "mute", "Loading branches…" }
                            } else if cross_fork() && !fork_branches.read().is_empty() {
                                select {
                                    value: "{np_head}",
                                    onchange: move |e| np_head.set(e.value()),
                                    for b in fork_branches.read().iter() {
                                        option { value: "{b.name}", "{b.name}" }
                                    }
                                }
                            } else {
                                input { placeholder: "feat/change", value: "{np_head}", oninput: move |e| np_head.set(e.value()) }
                            }
                            label { "base branch" }
                            input { value: "{np_base}", oninput: move |e| np_base.set(e.value()) }
                            label { "labels" }
                            input { placeholder: "enhancement, review", value: "{np_labels}", oninput: move |e| np_labels.set(e.value()) }
                        }
                        MarkdownAttachmentEditor {
                            repo: repo.full_name.clone(),
                            value: np_body,
                            placeholder: "Describe these changes…".to_owned(),
                            transport: transport.clone(),
                            on_flash,
                        }
                        div { class: "actions",
                            {
                                let rn = repo.full_name.clone();
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        disabled: cross_fork() && fork_branches_loading(),
                                        onclick: move |_| {
                                            let labels: Vec<String> = np_labels()
                                                .split(',')
                                                .map(|s| s.trim().to_owned())
                                                .filter(|s| !s.is_empty())
                                                .collect();
                                            let head_repo = cross_fork()
                                                .then(|| selected_fork().trim().to_owned())
                                                .filter(|s| !s.is_empty());
                                            let req = CreatePatchReq {
                                                title: np_title().trim().to_owned(),
                                                body: np_body(),
                                                head_branch: np_head().trim().to_owned(),
                                                base_branch: np_base().trim().to_owned(),
                                                head_repo,
                                                labels,
                                                draft: np_draft(),
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.create_patch(&client, rname, req).await {
                                                    Ok(r) => {
                                                        np_title.set(String::new());
                                                        np_head.set(String::new());
                                                        np_labels.set(String::new());
                                                        np_draft.set(false);
                                                        np_body.set(String::new());
                                                        selected_tpl.set(String::new());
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
                            div { class: "issue-row open-row",
                                span { class: "issue-icon {patch.state}",
                                    Icon { name: icon.to_owned(), size: 16 }
                                }
                                div { class: "issue-main",
                                    div { class: "issue-title-line",
                                        a {
                                            class: "issue-title row-target",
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
                                            if patch.is_draft && patch.state != "draft" {
                                                Badge { label: "draft".to_owned(), tone: StatusTone::Warn }
                                            }
                                            if patch.locked {
                                                Badge { label: "locked".to_owned(), tone: StatusTone::Warn }
                                            }
                                            if let Some(ms) = &patch.milestone {
                                                Badge { label: format!("milestone: {ms}"), tone: StatusTone::None }
                                            }
                                            {render_jj_badges(patch.change_id.as_deref(), None, false, !patch.conflicts.is_empty(), patch.divergent)}
                                            if patch.stack_id.is_some() {
                                                Badge { label: "stacked".to_owned(), tone: StatusTone::Ok }
                                            }
                                            for l in &patch.labels {
                                                Badge { label: l.clone(), tone: StatusTone::None }
                                            }
                                        }
                                    }
                                    div { class: "issue-sub",
                                        if let Some(fork_path) = &patch.head_repo_path {
                                            span { class: "cross-fork-badge",
                                                code { "{fork_path}:{patch.head_branch}" }
                                                " → "
                                                code { "{patch.base_branch}" }
                                            }
                                        } else {
                                            code { "{patch.head_branch}" }
                                            " → "
                                            code { "{patch.base_branch}" }
                                        }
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

#[derive(Clone)]
enum PatchTimelineEntry {
    Review(PatchReview),
    Comment(IssueComment),
}

impl PatchTimelineEntry {
    fn created_at(&self) -> &str {
        match self {
            Self::Review(r) => &r.created_at,
            Self::Comment(c) => &c.created_at,
        }
    }
}

/// Collects all patches connected to `anchor` via `stack_id` or `stack_parent_change_id` links,
/// returned in topological merge order.
pub(crate) fn collect_patch_stack(all: &[GitPatch], anchor: &GitPatch) -> Vec<GitPatch> {
    let mut selected = vec![false; all.len()];
    let mut queue = Vec::new();
    for (i, p) in all.iter().enumerate() {
        let same_anchor = p.number == anchor.number && p.id == anchor.id;
        let same_stack = anchor
            .stack_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .is_some_and(|sid| p.stack_id.as_deref() == Some(sid));
        if same_anchor || same_stack {
            selected[i] = true;
            queue.push(i);
        }
    }
    while let Some(idx) = queue.pop() {
        let cur = &all[idx];
        let cur_cid = cur.change_id.as_deref().filter(|s| !s.is_empty());
        let cur_parent = cur
            .stack_parent_change_id
            .as_deref()
            .filter(|s| !s.is_empty());
        let cur_sid = cur.stack_id.as_deref().filter(|s| !s.is_empty());
        for (j, other) in all.iter().enumerate() {
            if selected[j] {
                continue;
            }
            let other_cid = other.change_id.as_deref().filter(|s| !s.is_empty());
            let other_parent = other
                .stack_parent_change_id
                .as_deref()
                .filter(|s| !s.is_empty());
            let other_sid = other.stack_id.as_deref().filter(|s| !s.is_empty());
            let linked = (cur_sid.is_some() && cur_sid == other_sid)
                || (cur_cid.is_some() && cur_cid == other_parent)
                || (cur_parent.is_some() && cur_parent == other_cid);
            if linked {
                selected[j] = true;
                queue.push(j);
            }
        }
    }
    let items: Vec<GitPatch> = all
        .iter()
        .enumerate()
        .filter(|&(i, _)| selected[i])
        .map(|(_, p)| p.clone())
        .collect();
    sort_stack_topologically(&items)
}

/// Orders stacked patches topologically from base to tip, breaking ties by patch number.
pub(crate) fn sort_stack_topologically(patches: &[GitPatch]) -> Vec<GitPatch> {
    let mut by_num: Vec<GitPatch> = patches.to_vec();
    by_num.sort_by_key(|p| p.number);
    let change_to_idx: BTreeMap<&str, usize> = by_num
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            p.change_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|cid| (cid, i))
        })
        .collect();
    let mut indegree = vec![0usize; by_num.len()];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); by_num.len()];
    for (i, p) in by_num.iter().enumerate() {
        if let Some(parent_cid) = p
            .stack_parent_change_id
            .as_deref()
            .filter(|s| !s.is_empty())
            && let Some(&parent_idx) = change_to_idx.get(parent_cid)
            && parent_idx != i
        {
            children[parent_idx].push(i);
            indegree[i] += 1;
        }
    }
    let mut ready: BTreeSet<usize> = indegree
        .iter()
        .enumerate()
        .filter_map(|(i, &deg)| (deg == 0).then_some(i))
        .collect();
    let mut order = Vec::with_capacity(by_num.len());
    let mut visited = vec![false; by_num.len()];
    while let Some(idx) = ready.pop_first() {
        if visited[idx] {
            continue;
        }
        visited[idx] = true;
        order.push(idx);
        for &child in &children[idx] {
            indegree[child] = indegree[child].saturating_sub(1);
            if indegree[child] == 0 {
                ready.insert(child);
            }
        }
    }
    for (i, seen) in visited.iter().enumerate() {
        if !seen {
            order.push(i);
        }
    }
    order.into_iter().map(|i| by_num[i].clone()).collect()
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
    let mut delete_branch = use_signal(|| false);
    let mut verdict = use_signal(|| "comment".to_owned());
    let mut rev_path = use_signal(String::new);
    let mut rev_line = use_signal(String::new);
    let mut rev_side = use_signal(|| "new".to_owned());
    let mut rev_body = use_signal(String::new);
    let mut rev_reply_to = use_signal(|| None::<(String, String)>);
    let mut active_inline_file = use_signal(|| None::<String>);
    let mut inline_line = use_signal(String::new);
    let mut inline_side = use_signal(|| "new".to_owned());
    let mut inline_body = use_signal(String::new);
    let mut inline_reply_to = use_signal(|| None::<(String, String)>);
    let mut selected_diff_file = use_signal(|| None::<String>);
    let mut viewed_files = use_signal(BTreeSet::<String>::new);
    let mut collapsed_files = use_signal(BTreeSet::<String>::new);
    let mut interdiff_base = use_signal(String::new);
    let mut interdiff_head = use_signal(String::new);
    let mut show_interdiff = use_signal(|| false);
    let mut show_evolog = use_signal(|| false);
    let mut reverting = use_signal(|| false);
    let mut revert_draft = use_signal(|| false);
    let mut stack_busy = use_signal(|| false);
    let mut stack_merge_strategy = use_signal(|| "rebase".to_owned());
    let mut show_update_rev = use_signal(|| false);
    let mut upd_head = use_signal(|| patch.head_branch.clone());
    let mut upd_desc = use_signal(String::new);
    let mut editing_patch = use_signal(|| false);
    let mut edit_title = use_signal(|| patch.title.clone());
    let mut edit_body = use_signal(|| patch.body.clone());
    let mut edit_base = use_signal(|| patch.base_branch.clone());
    let mut labels_input = use_signal(|| patch.labels.join(", "));
    let mut milestone_sel = use_signal(|| patch.milestone.clone().unwrap_or_default());
    let mut editing_comment_id = use_signal(|| None::<String>);
    let mut editing_comment_body = use_signal(String::new);
    let mut readiness = use_signal(|| None::<PatchReadiness>);
    let mut suggested_reviewers = use_signal(Vec::<ReviewerSuggestion>::new);
    let viewer = viewer_name();

    let patch_sync = (
        patch.title.clone(),
        patch.body.clone(),
        patch.base_branch.clone(),
        patch.labels.clone(),
        patch.milestone.clone(),
    );
    use_effect(use_reactive((&patch_sync,), move |(next,)| {
        let (t, b, base, lbls, ms) = next;
        if !*editing_patch.peek() {
            edit_title.set(t);
            edit_body.set(b);
            edit_base.set(base);
        }
        labels_input.set(lbls.join(", "));
        milestone_sel.set(ms.unwrap_or_default());
    }));

    let patch_id = if patch.id.is_empty() {
        patch.number.to_string()
    } else {
        patch.id.clone()
    };

    let progress = use_progress(
        repo.full_name.clone(),
        patch_id.clone(),
        signed_in,
        sub,
        viewed_files,
    );
    let is_cross_fork = patch.head_repo_path.is_some();
    let rn_cmp = repo.full_name.clone();
    let pnum_eff = patch.number;
    let pid_eff = patch_id.clone();
    let t_cmp = transport.clone();
    let refresh_sig = (
        patch.reviews.len(),
        patch.revisions.len(),
        patch.state.clone(),
        patch.is_draft,
        patch.base_branch.clone(),
        patch.head_branch.clone(),
        is_cross_fork,
    );
    use_effect(use_reactive((&refresh_sig,), move |(sig,)| {
        let (_, _, _, _, b, h, cross_fork_now) = sig;
        let client = t_cmp.clone();
        let rname = rn_cmp.clone();
        let pid = pid_eff.clone();
        let ci_ref = if cross_fork_now {
            Some(format!("refs/pull/{pnum_eff}/head"))
        } else {
            (!h.is_empty()).then_some(h.clone())
        };
        let need_compare = !cross_fork_now && !b.is_empty() && !h.is_empty() && b != h && {
            let st = store.read();
            st.compare_base != b || st.compare_head != h || st.compare.data().is_none()
        };
        spawn(async move {
            let (merge_res, diff_res, runs_res, cmp_res, rd_res, sr_res) = futures_util::join!(
                VecoStore::fetch_patch_mergeable(&client, &rname, &pid),
                VecoStore::fetch_patch_diff(&client, &rname, &pid),
                VecoStore::fetch_ci_runs(&client, &rname, ci_ref.as_deref()),
                async {
                    if need_compare {
                        Some(VecoStore::fetch_compare(&client, &rname, &b, &h).await)
                    } else {
                        None
                    }
                },
                VecoStore::fetch_patch_readiness(&client, &rname, &pid),
                VecoStore::fetch_patch_suggested_reviewers(&client, &rname, &pid),
            );
            let same_patch = {
                let mut st = store.write();
                let same = st
                    .active_repo
                    .as_ref()
                    .is_some_and(|r| r.full_name == rname)
                    && st.active_patch_num == Some(pnum_eff);
                if same {
                    if let Ok(m) = merge_res {
                        st.patch_mergeability = Some(m);
                    }
                    match diff_res {
                        Ok(d) => st.patch_diff = LoadState::Ready(d),
                        Err(e) => st.patch_diff = LoadState::Error(e),
                    }
                    match runs_res {
                        Ok(runs) => st.ci_runs = LoadState::Ready(runs),
                        Err(e) => st.ci_runs = LoadState::Error(e),
                    }
                    if let Some(cmp_r) = cmp_res {
                        st.compare_base = b;
                        st.compare_head = h;
                        match cmp_r {
                            Ok(c) => st.compare = LoadState::Ready(c),
                            Err(e) => st.compare = LoadState::Error(e),
                        }
                    }
                }
                same
            };
            if same_patch {
                if let Ok(rd) = rd_res {
                    readiness.set(Some(rd));
                }
                if let Ok(sr) = sr_res {
                    suggested_reviewers.set(sr);
                }
            }
        });
    }));

    let snap = store.read().clone();
    let ci_runs = snap.ci_runs.data().cloned().unwrap_or_default();
    let latest_rev_oid = patch
        .revisions
        .last()
        .map(|r| r.oid.clone())
        .filter(|s| !s.is_empty());
    let cmp_data = snap.compare.data().cloned();
    let patch_diff_data = snap.patch_diff.data().cloned();
    let interdiff_data = snap.interdiff.data().cloned();
    let patch_commits = patch_diff_data
        .as_ref()
        .filter(|d| !d.commits.is_empty())
        .map(|d| d.commits.clone())
        .or_else(|| cmp_data.as_ref().map(|c| c.commits.clone()))
        .unwrap_or_default();
    let effective_files = if !patch.files.is_empty() {
        patch.files.clone()
    } else if let Some(d) = patch_diff_data.as_ref().filter(|d| !d.files.is_empty()) {
        d.files.clone()
    } else {
        cmp_data.map(|c| c.files).unwrap_or_default()
    };

    let (is_mergeable, conflicts) = match snap.patch_mergeability.as_ref() {
        Some(m) => (m.mergeable, m.conflicts.clone()),
        None => (patch.mergeable, patch.conflicts.clone()),
    };
    let is_draft = patch.is_draft || patch.state == "draft";
    let is_open_or_draft = patch.state == "open" || patch.state == "draft";

    let total_add: u32 = effective_files.iter().map(|f| f.additions).sum();
    let total_del: u32 = effective_files.iter().map(|f| f.deletions).sum();

    let mut latest_reviewers: BTreeMap<String, String> = BTreeMap::new();
    for r in &patch.reviews {
        latest_reviewers.insert(r.author.clone(), r.verdict.clone());
    }

    let mut timeline: Vec<PatchTimelineEntry> =
        Vec::with_capacity(patch.reviews.len() + patch.comments.len());
    for r in &patch.reviews {
        timeline.push(PatchTimelineEntry::Review(r.clone()));
    }
    for c in &patch.comments {
        timeline.push(PatchTimelineEntry::Comment(c.clone()));
    }
    timeline.sort_by(|a, b| a.created_at().cmp(b.created_at()));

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
                div { class: "inline-actions", style: "gap:6px",
                    if patch.change_id.is_some() || latest_rev_oid.is_some() {
                        button {
                            r#type: "button",
                            class: if show_evolog() { "gbtn sm primary" } else { "gbtn sm" },
                            onclick: move |_| show_evolog.set(!show_evolog()),
                            Icon { name: "history".to_owned(), size: 13 }
                            span { "Evolog" }
                        }
                    }
                    if signed_in && patch.state == "merged" {
                        {
                            let rn = repo.full_name.clone();
                            let pid = patch_id.clone();
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm",
                                    disabled: reverting(),
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let rname = rn.clone();
                                        let pid_req = pid.clone();
                                        let draft = revert_draft().then_some(true);
                                        reverting.set(true);
                                        spawn(async move {
                                            let req = RevertPatchReq { title: None, draft };
                                            match VecoStore::post_revert_patch(&client, &rname, &pid_req, &req).await {
                                                Ok(created) => {
                                                    let mut tmp = store.peek().clone();
                                                    tmp.load_active_tab(&client).await;
                                                    tmp.reload_active_summary(&client).await;
                                                    {
                                                        let mut live = store.write();
                                                        if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname) {
                                                            live.patches = tmp.patches;
                                                            if let Some(summary) = tmp.active_repo {
                                                                live.active_repo = Some(summary);
                                                            }
                                                            if created.number > 0 {
                                                                if let LoadState::Ready(list) = &mut live.patches
                                                                    && !list.iter().any(|p| p.number == created.number)
                                                                {
                                                                    list.insert(0, created.clone());
                                                                }
                                                                live.active_patch_num = Some(created.number);
                                                            }
                                                        }
                                                    }
                                                    if created.number > 0 {
                                                        on_flash.call(Flash::success(format!(
                                                            "Opened revert patch #{}: {}",
                                                            created.number, created.title
                                                        )));
                                                    } else {
                                                        on_flash.call(Flash::success(format!(
                                                            "Opened revert patch: {}",
                                                            created.title
                                                        )));
                                                    }
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            reverting.set(false);
                                        });
                                    },
                                    Icon { name: "refresh".to_owned(), size: 13 }
                                    span { if reverting() { "Reverting…" } else { "Revert patch" } }
                                }
                            }
                        }
                    }
                    if signed_in {
                        button {
                            r#type: "button",
                            class: "gbtn sm",
                            onclick: {
                                let cur_t = patch.title.clone();
                                let cur_b = patch.body.clone();
                                let cur_base = patch.base_branch.clone();
                                move |_| {
                                    if !editing_patch() {
                                        edit_title.set(cur_t.clone());
                                        edit_body.set(cur_b.clone());
                                        edit_base.set(cur_base.clone());
                                    }
                                    editing_patch.set(!editing_patch());
                                }
                            },
                            Icon { name: "edit".to_owned(), size: 13 }
                            span { "Edit" }
                        }
                    }
                    button {
                        r#type: "button",
                        class: "gbtn sm ghost",
                        onclick: move |_| store.write().active_patch_num = None,
                        "← All Patches"
                    }
                }
            }
            div { class: "inline-actions mute", style: "flex-wrap:wrap;gap:6px",
                Badge {
                    label: patch.state.clone(),
                    tone: match patch.state.as_str() {
                        "open" => StatusTone::Ok,
                        "draft" => StatusTone::Warn,
                        "closed" => StatusTone::Fail,
                        _ => StatusTone::None,
                    },
                }
                if is_draft && patch.state != "draft" {
                    Badge { label: "draft".to_owned(), tone: StatusTone::Warn }
                }
                if patch.locked {
                    Badge { label: "locked".to_owned(), tone: StatusTone::Warn }
                }
                if let Some(ms) = &patch.milestone {
                    Badge { label: format!("milestone: {ms}"), tone: StatusTone::None }
                }
                if !patch.revisions.is_empty() {
                    Badge { label: format!("Rev {}", patch.revisions.len()), tone: StatusTone::None }
                }
                {render_jj_badges(patch.change_id.as_deref(), None, false, !patch.conflicts.is_empty(), patch.divergent)}
                if let Some(fork_path) = &patch.head_repo_path {
                    span { class: "cross-fork-badge",
                        code { "{fork_path}:{patch.head_branch}" }
                        " → "
                        code { "{patch.base_branch}" }
                    }
                } else {
                    span {
                        code { "{patch.head_branch}" }
                        " → "
                        code { "{patch.base_branch}" }
                    }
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

        if signed_in && editing_patch() {
            div { class: "gbox", style: "margin-bottom:var(--s3)",
                div { class: "gbox-head",
                    span { "Edit Patch" }
                    button { r#type: "button", class: "blob-icon-btn", onclick: move |_| editing_patch.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "gbox-body",
                    div { class: "stack",
                        div { class: "fields",
                            label { "title" }
                            input { value: "{edit_title}", oninput: move |e| edit_title.set(e.value()) }
                            label { "base branch" }
                            if repo.branches.is_empty() {
                                input { value: "{edit_base}", oninput: move |e| edit_base.set(e.value()) }
                            } else {
                                select {
                                    value: "{edit_base}",
                                    onchange: move |e| edit_base.set(e.value()),
                                    for b in &repo.branches {
                                        option { value: "{b}", "{b}" }
                                    }
                                }
                            }
                        }
                        textarea {
                            placeholder: "Patch description in Markdown…",
                            value: "{edit_body}",
                            oninput: move |e| edit_body.set(e.value()),
                        }
                        div { class: "actions",
                            {
                                let rn = repo.full_name.clone();
                                let pid = patch_id.clone();
                                let cur_base = patch.base_branch.clone();
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let title_v = edit_title().trim().to_owned();
                                            if title_v.is_empty() {
                                                on_flash.call(Flash::error("Patch title cannot be empty"));
                                                return;
                                            }
                                            let next_base = edit_base().trim().to_owned();
                                            let base_opt = (!next_base.is_empty() && next_base != cur_base)
                                                .then_some(next_base);
                                            let req = EditPatchReq {
                                                id: pid.clone(),
                                                title: Some(title_v),
                                                body: Some(edit_body()),
                                                base: base_opt,
                                            };
                                            let client = c.clone();
                                            let rname = rn.clone();
                                            let pid_async = pid.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.edit_patch(&client, &rname, req).await {
                                                    Ok(r) => {
                                                        editing_patch.set(false);
                                                        let _ = st.load_patch_diff(&client, &rname, &pid_async).await;
                                                        let _ = st.load_patch_mergeable(&client, &rname, &pid_async).await;
                                                        on_flash.call(Flash::success(r.message));
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Save changes"
                                    }
                                }
                            }
                            button {
                                r#type: "button",
                                class: "ghost",
                                onclick: move |_| editing_patch.set(false),
                                "Cancel"
                            }
                        }
                    }
                }
            }
        }

        if show_evolog() {
            super::visuals::EvologPanel {
                key: "{repo.full_name}:{patch.number}:{latest_rev_oid.as_deref().unwrap_or_default()}",
                repo: repo.full_name.clone(),
                change_id: patch.change_id.clone(),
                rev: latest_rev_oid.clone(),
                transport: transport.clone(),
                store,
                on_close: move |_| show_evolog.set(false),
            }
        }

        {
            let stack_items: Vec<GitPatch> = store
                .read()
                .patches
                .data()
                .map(|all| collect_patch_stack(all, &patch))
                .unwrap_or_default();
            let total = stack_items.len();
            let effective_sid = patch.stack_id.clone().or_else(|| {
                stack_items
                    .iter()
                    .find_map(|p| p.stack_id.clone().filter(|s| !s.is_empty()))
            });
            let has_open_in_stack = stack_items
                .iter()
                .any(|p| matches!(p.state.as_str(), "open" | "draft"));
            let sid_restack = effective_sid.clone();
            let sid_merge = effective_sid;
            let pid_restack = patch_id.clone();
            let pid_merge = patch_id.clone();
            let rn_restack = repo.full_name.clone();
            let rn_merge = repo.full_name.clone();
            let pid_reload1 = patch_id.clone();
            let pid_reload2 = patch_id.clone();
            let pnum_reload1 = patch.number;
            let pnum_reload2 = patch.number;
            let c_restack = transport.clone();
            let c_merge = transport.clone();
            rsx! {
                if total > 1 {
                    div { class: "jj-stack-card",
                        div { class: "jj-stack-head", style: "justify-content:space-between;flex-wrap:wrap",
                            span { class: "inline-actions", style: "gap:8px",
                                Icon { name: "branch".to_owned(), size: 14 }
                                strong { "Jujutsu Patch Stack" }
                                span { class: "mute", "{total} linked changes · merge order" }
                            }
                            if signed_in && has_open_in_stack {
                                div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm",
                                        disabled: stack_busy(),
                                        onclick: move |_| {
                                            stack_busy.set(true);
                                            let client = c_restack.clone();
                                            let rname = rn_restack.clone();
                                            let pid = pid_reload1.clone();
                                            let req = StackRestackReq {
                                                stack_id: sid_restack.clone(),
                                                patch_id: sid_restack.is_none().then(|| pid_restack.clone()),
                                            };
                                            spawn(async move {
                                                match VecoStore::restack_patch_stack(&client, &rname, &req).await {
                                                    Ok(rep) => {
                                                        let msg = if rep.conflicts.is_empty() {
                                                            format!("Restacked {} patch(es)", rep.restacked.len())
                                                        } else {
                                                            format!(
                                                                "Restacked {} patch(es) with {} conflict(s): {}",
                                                                rep.restacked.len(),
                                                                rep.conflicts.len(),
                                                                rep.conflicts.join(", ")
                                                            )
                                                        };
                                                        on_flash.call(if rep.conflicts.is_empty() {
                                                            Flash::success(msg)
                                                        } else {
                                                            Flash::info(msg)
                                                        });
                                                        let mut tmp = store.peek().clone();
                                                        tmp.load_active_tab(&client).await;
                                                        let merge_res = VecoStore::fetch_patch_mergeable(&client, &rname, &pid).await;
                                                        let diff_res = VecoStore::fetch_patch_diff(&client, &rname, &pid).await;
                                                        let mut live = store.write();
                                                        if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname) {
                                                            live.patches = tmp.patches;
                                                            if live.active_patch_num == Some(pnum_reload1) {
                                                                if let Ok(m) = merge_res {
                                                                    live.patch_mergeability = Some(m);
                                                                }
                                                                if let Ok(d) = diff_res {
                                                                    live.patch_diff = LoadState::Ready(d);
                                                                }
                                                            }
                                                        }
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                stack_busy.set(false);
                                            });
                                        },
                                        Icon { name: "refresh".to_owned(), size: 12 }
                                        span { "Restack Stack" }
                                    }
                                    select {
                                        aria_label: "Stack merge strategy",
                                        value: "{stack_merge_strategy}",
                                        onchange: move |e| stack_merge_strategy.set(e.value()),
                                        option { value: "rebase", "Rebase" }
                                        option { value: "merge", "Merge" }
                                        option { value: "squash", "Squash" }
                                    }
                                    ConfirmButton {
                                        label: "Merge Stack".to_owned(),
                                        class: "small".to_owned(),
                                        on_confirm: move |_| {
                                            stack_busy.set(true);
                                            let client = c_merge.clone();
                                            let rname = rn_merge.clone();
                                            let pid = pid_reload2.clone();
                                            let req = StackMergeReq {
                                                stack_id: sid_merge.clone(),
                                                patch_id: sid_merge.is_none().then(|| pid_merge.clone()),
                                                strategy: Some(stack_merge_strategy()),
                                                delete_branches: Some(false),
                                            };
                                            spawn(async move {
                                                match VecoStore::merge_patch_stack(&client, &rname, &req).await {
                                                    Ok(rep) => {
                                                        let msg = match (&rep.stopped_at, &rep.reason) {
                                                            (Some(at), Some(reason)) => format!(
                                                                "Merged {} patch(es); stopped at {at}: {reason}",
                                                                rep.merged.len()
                                                            ),
                                                            (Some(at), None) => format!(
                                                                "Merged {} patch(es); stopped at {at}",
                                                                rep.merged.len()
                                                            ),
                                                            _ => format!("Merged {} patch(es) in stack", rep.merged.len()),
                                                        };
                                                        on_flash.call(if rep.stopped_at.is_none() {
                                                            Flash::success(msg)
                                                        } else {
                                                            Flash::info(msg)
                                                        });
                                                        let mut tmp = store.peek().clone();
                                                        tmp.load_active_tab(&client).await;
                                                        tmp.reload_active_summary(&client).await;
                                                        let merge_res = VecoStore::fetch_patch_mergeable(&client, &rname, &pid).await;
                                                        let mut live = store.write();
                                                        if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname) {
                                                            live.patches = tmp.patches;
                                                            live.active_repo = tmp.active_repo;
                                                            if live.active_patch_num == Some(pnum_reload2)
                                                                && let Ok(m) = merge_res
                                                            {
                                                                live.patch_mergeability = Some(m);
                                                            }
                                                        }
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                stack_busy.set(false);
                                            });
                                        },
                                    }
                                }
                            }
                        }
                        ol { class: "jj-stack-list",
                            for (idx, sp) in stack_items.iter().enumerate() {
                                {
                                    let is_cur = sp.number == patch.number;
                                    let sp_num = sp.number;
                                    let sp_tone = match sp.state.as_str() {
                                        "merged" | "accepted" => StatusTone::Ok,
                                        "closed" => StatusTone::Fail,
                                        "draft" => StatusTone::Warn,
                                        _ => StatusTone::None,
                                    };
                                    rsx! {
                                        li { class: if is_cur { "jj-stack-item on" } else { "jj-stack-item" },
                                            span { class: "jj-stack-idx", "{idx + 1}/{total}" }
                                            a {
                                                href: "#",
                                                onclick: move |e| {
                                                    e.prevent_default();
                                                    store.write().active_patch_num = Some(sp_num);
                                                },
                                                "#{sp.number} {sp.title}"
                                            }
                                            {render_jj_badges(sp.change_id.as_deref(), None, false, !sp.conflicts.is_empty(), sp.divergent)}
                                            Badge { label: sp.state.clone(), tone: sp_tone }
                                        }
                                    }
                                }
                            }
                        }
                    }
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
                    class: if sub() == "commits" { "on" } else { "" },
                    onclick: move |_| sub.set("commits".to_owned()),
                    Icon { name: "commit".to_owned(), size: 15 }
                    span { class: "label", "Commits" }
                    span { class: "count", "{patch_commits.len()}" }
                }
                button {
                    r#type: "button",
                    class: if sub() == "files" { "on" } else { "" },
                    onclick: move |_| sub.set("files".to_owned()),
                    Icon { name: "file-diff".to_owned(), size: 15 }
                    span { class: "label", "Files Changed" }
                    span { class: "count", "{effective_files.len()}" }
                }
                if signed_in{
                    button{r#type:"button",class:if sub()=="review"{"on"}else{""},onclick:move |_|sub.set("review".to_owned()),
                        Icon{name:"check".to_owned(),size:15}
                        span{class:"label","Review"}
                    }
                }
            }
        }

        if sub()=="review" && signed_in { ReviewDesk{repo:repo.full_name.clone(),id:patch_id.clone()} } else if sub() == "commits" {
            div { class: "gbox",
                div { class: "gbox-head",
                    span { "{patch_commits.len()} Commits in {patch.head_branch} → {patch.base_branch}" }
                }
                if patch_commits.is_empty() {
                    div { class: "gbox-body empty", "No distinct commits found between {patch.base_branch} and {patch.head_branch}." }
                } else {
                    for c in &patch_commits {
                        {
                            let sha_open = c.sha.clone();
                            let rn = repo.full_name.clone();
                            let cl = transport.clone();
                            let short7: String = c.sha.chars().take(7).collect();
                            rsx! {
                                div { class: "gbox-row",
                                    div { class: "inline-actions", style: "gap:8px",
                                        {mini_avatar(&c.author)}
                                        a {
                                            class: "commit-msg-link",
                                            href: "#",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                let client = cl.clone();
                                                let rname = rn.clone();
                                                let s = sha_open.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    if let Ok(detail) = st.fetch_commit_detail(&client, &rname, &s).await {
                                                        st.active_commit = Some(detail);
                                                        st.active_tab = RepoTab::Commits;
                                                        st.active_patch_num = None;
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "{c.message}"
                                        }
                                    }
                                    span { class: "inline-actions", style: "gap:8px",
                                        span { class: "mute", "{c.author} · {rel_time(&c.date)}" }
                                        span { class: "commit-sha", "{short7}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if sub() == "files" {
            if !patch.revisions.is_empty() || signed_in {
                div { class: "gbox", style: "margin-bottom:var(--s3)",
                    div { class: "gbox-head",
                        span { class: "inline-actions",
                            Icon { name: "history".to_owned(), size: 14 }
                            span { "Revisions ({patch.revisions.len().max(1)})" }
                        }
                        div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                            if patch.revisions.len() >= 2 {
                                select {
                                    value: "{interdiff_base}",
                                    onchange: move |e| interdiff_base.set(e.value()),
                                    option { value: "", "Previous rev (auto)" }
                                    for rev in &patch.revisions {
                                        {
                                            let val = if rev.index > 0 {
                                                rev.index.to_string()
                                            } else {
                                                rev.oid.clone()
                                            };
                                            rsx! {
                                                option { value: "{val}", "Rev {rev.index} ({rev.oid.chars().take(7).collect::<String>()})" }
                                            }
                                        }
                                    }
                                }
                                span { class: "mute", "→" }
                                select {
                                    value: "{interdiff_head}",
                                    onchange: move |e| interdiff_head.set(e.value()),
                                    option { value: "", "Latest rev (auto)" }
                                    for rev in &patch.revisions {
                                        {
                                            let val = if rev.index > 0 {
                                                rev.index.to_string()
                                            } else {
                                                rev.oid.clone()
                                            };
                                            rsx! {
                                                option { value: "{val}", "Rev {rev.index} ({rev.oid.chars().take(7).collect::<String>()})" }
                                            }
                                        }
                                    }
                                }
                                {
                                    let rn = repo.full_name.clone();
                                    let pid = patch_id.clone();
                                    let pnum = patch.number;
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm",
                                            onclick: move |_| {
                                                let b = interdiff_base();
                                                let h = interdiff_head();
                                                if !b.is_empty() && !h.is_empty() && b == h {
                                                    on_flash.call(Flash::error("Select two different revisions for interdiff."));
                                                    return;
                                                }
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                let pid_a = pid.clone();
                                                show_interdiff.set(true);
                                                store.write().interdiff = LoadState::Loading;
                                                spawn(async move {
                                                    let from_opt = (!b.is_empty()).then_some(b.as_str());
                                                    let to_opt = (!h.is_empty()).then_some(h.as_str());
                                                    let res = VecoStore::fetch_patch_interdiff(
                                                        &client,
                                                        &rname,
                                                        &pid_a,
                                                        from_opt,
                                                        to_opt,
                                                    )
                                                    .await;
                                                    let mut live = store.write();
                                                    if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname)
                                                        && live.active_patch_num == Some(pnum)
                                                    {
                                                        match res {
                                                            Ok(idiff) => live.interdiff = LoadState::Ready(idiff),
                                                            Err(e) => {
                                                                on_flash.call(Flash::error(e.message.clone()));
                                                                live.interdiff = LoadState::Error(e);
                                                            }
                                                        }
                                                    }
                                                });
                                            },
                                            "Interdiff"
                                        }
                                    }
                                }
                                if show_interdiff() {
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm ghost",
                                        onclick: move |_| show_interdiff.set(false),
                                        "Back to full diff"
                                    }
                                }
                            }
                            if signed_in && is_open_or_draft {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm",
                                    onclick: move |_| show_update_rev.set(!show_update_rev()),
                                    Icon { name: "refresh".to_owned(), size: 13 }
                                    span { "Update Revision" }
                                }
                            }
                        }
                    }
                    if !patch.revisions.is_empty() {
                        div { class: "gbox-body rev-pills",
                            for rev in &patch.revisions {
                                {
                                    let short_oid: String = rev.oid.chars().take(7).collect();
                                    rsx! {
                                        span { class: "pill", title: "{rev.description}",
                                            b { "Rev {rev.index}" }
                                            " "
                                            code { "{short_oid}" }
                                            if !rev.timestamp.is_empty() {
                                                span { class: "mute", " · {rel_time(&rev.timestamp)}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if signed_in && show_update_rev() {
                        div { class: "gbox-body", style: "border-top:1px solid var(--line)",
                            div { class: "stack",
                                div { class: "fields",
                                    label { "head ref / commit" }
                                    input {
                                        placeholder: "branch or commit SHA",
                                        value: "{upd_head}",
                                        oninput: move |e| upd_head.set(e.value()),
                                    }
                                    label { "revision note" }
                                    input {
                                        placeholder: "What changed in this revision?",
                                        value: "{upd_desc}",
                                        oninput: move |e| upd_desc.set(e.value()),
                                    }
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
                                                    let h = upd_head().trim().to_owned();
                                                    let d = upd_desc().trim().to_owned();
                                                    let req = UpdatePatchReq {
                                                        id: pid.clone(),
                                                        head: (!h.is_empty()).then_some(h),
                                                        description: (!d.is_empty()).then_some(d),
                                                    };
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let pid_async = pid.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.update_patch(&client, &rname, req).await {
                                                            Ok(r) => {
                                                                upd_desc.set(String::new());
                                                                show_update_rev.set(false);
                                                                let _ = st.load_patch_diff(&client, &rname, &pid_async).await;
                                                                let _ = st.load_patch_mergeable(&client, &rname, &pid_async).await;
                                                                on_flash.call(Flash::success(r.message));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Push Revision"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if show_interdiff() {
                if let Some(idiff) = &interdiff_data {
                    div { class: "gbox", style: "margin-bottom:var(--s4)",
                        div { class: "gbox-head",
                            span { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                span { "Rebase-aware Interdiff ({idiff.files.len()} file(s))" }
                                if !idiff.from_head_oid.is_empty() && !idiff.to_head_oid.is_empty() {
                                    code {
                                        "{idiff.from_head_oid.chars().take(7).collect::<String>()} → {idiff.to_head_oid.chars().take(7).collect::<String>()}"
                                    }
                                }
                                if idiff.rebased_from_conflict {
                                    Badge { label: "Rebased with conflicts".to_owned(), tone: StatusTone::Warn }
                                }
                            }
                            div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                span { class: "nowrap",
                                    span { class: "diff-stat-add", "+{idiff.total_additions}" }
                                    " / "
                                    span { class: "diff-stat-del", "-{idiff.total_deletions}" }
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
                        if idiff.files.is_empty() {
                            div { class: "gbox-body empty", "No reviewer-relevant differences between the selected revisions." }
                        }
                    }
                    for f in &idiff.files {
                        details { class: "diff-card", open: true,
                            summary { class: "diff-head",
                                span { class: "inline-actions",
                                    Icon { name: "chevron-down".to_owned(), size: 14, class: "diff-chev".to_owned() }
                                    code { "{f.path}" }
                                }
                                span { class: "nowrap",
                                    span { class: "diff-stat-add", "+{f.additions}" }
                                    " / "
                                    span { class: "diff-stat-del", "-{f.deletions}" }
                                }
                            }
                            {render_diff_table(&f.patch, Some(&f.path), split())}
                        }
                    }
                } else if let LoadState::Error(err) = &snap.interdiff {
                    div { class: "gbox", div { class: "gbox-body empty", "{err.message}" } }
                } else {
                    div { class: "gbox", div { class: "gbox-body empty", "Loading rebase-aware interdiff…" } }
                }
            } else {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { class: "inline-actions",
                        Icon { name: "file-diff".to_owned(), size: 15 }
                        span { "Changed files ({effective_files.len()})" }
                        if !effective_files.is_empty() {
                            span { class: "mute", style: "font-weight:400;font-size:var(--site-font-tiny)",
                                "Viewed {viewed_files.read().len()}/{effective_files.len()}"
                            }
                        }
                    }
                    div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                        if selected_diff_file().is_some() {
                            button {
                                r#type: "button",
                                class: "gbtn sm",
                                onclick: move |_| selected_diff_file.set(None),
                                "All files"
                            }
                        }
                        if !effective_files.is_empty() {
                            button {
                                r#type: "button",
                                class: "gbtn sm ghost",
                                onclick: move |_| collapsed_files.set(BTreeSet::new()),
                                "Expand all"
                            }
                            {
                                let all_paths: BTreeSet<String> = effective_files.iter().map(|f| f.path.clone()).collect();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm ghost",
                                        onclick: move |_| collapsed_files.set(all_paths.clone()),
                                        "Collapse all"
                                    }
                                }
                            }
                        }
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
                if !effective_files.is_empty() {
                    div { class: "gbox-body", style: "display:flex;flex-wrap:wrap;gap:6px",
                        for f in &effective_files {
                            {
                                let fp = f.path.clone();
                                let is_sel = selected_diff_file().as_deref() == Some(f.path.as_str());
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: if is_sel { "gbtn sm primary" } else { "gbtn sm" },
                                        onclick: move |_| {
                                            if selected_diff_file().as_deref() == Some(fp.as_str()) {
                                                selected_diff_file.set(None);
                                            } else {
                                                selected_diff_file.set(Some(fp.clone()));
                                            }
                                        },
                                        code { "{f.path}" }
                                        span { class: "diff-stat-add", "+{f.additions}" }
                                        span { class: "diff-stat-del", "-{f.deletions}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if effective_files.is_empty() {
                div { class: "gbox", div { class: "gbox-body empty", "No file diffs attached to this patch." } }
            } else {
                for f in &effective_files {
                    if selected_diff_file().as_ref().is_none_or(|sel| sel == &f.path) {
                        {
                            let file_reviews: Vec<&PatchReview> = patch
                                .reviews
                                .iter()
                                .filter(|r| r.path.as_deref() == Some(f.path.as_str()))
                                .collect();
                            let fp_view = f.path.clone();
                            let fp_rev = f.path.clone();
                            let fp_submit = f.path.clone();
                            let fp_viewed = f.path.clone();
                            let fp_gutter = f.path.clone();
                            let rn_view = repo.full_name.clone();
                            let rf_view = if is_cross_fork {
                                latest_rev_oid
                                    .clone()
                                    .unwrap_or_else(|| format!("refs/pull/{}/head", patch.number))
                            } else {
                                patch.head_branch.clone()
                            };
                            let c_view = transport.clone();
                            let is_inline_open = active_inline_file().as_deref() == Some(f.path.as_str());
                            let is_viewed = viewed_files.read().contains(&f.path);
                            let is_open_card = !collapsed_files.read().contains(&f.path) && !is_viewed;
                            let gutter_cb = signed_in.then(|| {
                                let fp = fp_gutter.clone();
                                EventHandler::new(move |(ln, sd): (u32, String)| {
                                    active_inline_file.set(Some(fp.clone()));
                                    inline_line.set(ln.to_string());
                                    inline_side.set(sd);
                                    inline_reply_to.set(None);
                                })
                            });
                            rsx! {
                                details { class: if is_viewed { "diff-card diff-viewed" } else { "diff-card" }, open: is_open_card,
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
                                        span { class: "inline-actions", style: "gap:8px",
                                            span { class: "nowrap",
                                                span { class: "diff-stat-add", "+{f.additions}" }
                                                " / "
                                                span { class: "diff-stat-del", "-{f.deletions}" }
                                            }
                                            label {
                                                class: "diff-viewed-chk",
                                                onclick: move |e| e.stop_propagation(),
                                                input {
                                                    r#type: "checkbox",
                                                    checked: is_viewed,
                                                    onchange: move |_| {
                                                        let mut s = viewed_files.read().clone();
                                                        if !s.remove(&fp_viewed) {
                                                            s.insert(fp_viewed.clone());
                                                        }
                                                        if signed_in {progress.call((fp_viewed.clone(),s.contains(&fp_viewed)));} else {viewed_files.set(s);}
                                                    },
                                                }
                                                span { "Viewed" }
                                            }
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm",
                                                onclick: move |_| {
                                                    let client = c_view.clone();
                                                    let rname = rn_view.clone();
                                                    let rref = rf_view.clone();
                                                    let path = fp_view.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        st.active_tab = RepoTab::Code;
                                                        st.active_patch_num = None;
                                                        if let Ok(b) = st.fetch_blob(&client, &rname, Some(&rref), &path).await {
                                                            st.blob = Some(b);
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "View file"
                                            }
                                            if signed_in {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    onclick: move |_| {
                                                        if active_inline_file().as_deref() == Some(fp_rev.as_str()) {
                                                            active_inline_file.set(None);
                                                        } else {
                                                            active_inline_file.set(Some(fp_rev.clone()));
                                                            inline_reply_to.set(None);
                                                        }
                                                    },
                                                    Icon { name: "comment".to_owned(), size: 13 }
                                                    span { "Comment" }
                                                }
                                            }
                                        }
                                    }
                                    {render_diff_table_interactive(&f.patch, Some(&f.path), split(), gutter_cb)}
                                    if !file_reviews.is_empty() {
                                        div { class: "gbox-body", style: "border-top:1px solid var(--line);display:grid;gap:8px",
                                            for r in file_reviews {
                                                {
                                                    let rid_rep = r.id.clone();
                                                    let rauth_rep = r.author.clone();
                                                    let rpath_rep = f.path.clone();
                                                    let rline_rep = r.line;
                                                    let rside_rep = r.side.clone();
                                                    rsx! {
                                                        div { class: "tcard", style: "margin:0",
                                                            div { class: "th",
                                                                span { class: "inline-actions",
                                                                    b { "{r.author}" }
                                                                    if let Some(ln) = r.line {
                                                                        code { "L{ln}" }
                                                                    }
                                                                    if let Some(sd) = &r.side {
                                                                        Badge { label: sd.clone(), tone: StatusTone::None }
                                                                    }
                                                                    Badge {
                                                                        label: r.verdict.replace('_', " "),
                                                                        tone: match r.verdict.as_str() {
                                                                            "approved" => StatusTone::Ok,
                                                                            "changes_requested" => StatusTone::Fail,
                                                                            _ => StatusTone::None,
                                                                        },
                                                                    }
                                                                }
                                                                span { class: "inline-actions", style: "gap:6px",
                                                                    span { class: "mute", "{rel_time(&r.created_at)}" }
                                                                    if signed_in && !rid_rep.is_empty() {
                                                                        button {
                                                                            r#type: "button",
                                                                            class: "gbtn sm ghost",
                                                                            onclick: move |_| {
                                                                                active_inline_file.set(Some(rpath_rep.clone()));
                                                                                if let Some(ln) = rline_rep {
                                                                                    inline_line.set(ln.to_string());
                                                                                }
                                                                                if let Some(sd) = &rside_rep {
                                                                                    inline_side.set(sd.clone());
                                                                                }
                                                                                inline_reply_to.set(Some((rid_rep.clone(), rauth_rep.clone())));
                                                                            },
                                                                            "Reply"
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            if let Some(html) = &r.body_html {
                                                                div { class: "tb prose", dangerous_inner_html: "{html}" }
                                                            } else {
                                                                div { class: "tb prose", "{r.body}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if signed_in && is_inline_open {
                                        div { class: "gbox-body", style: "border-top:1px solid var(--line)",
                                            div { class: "stack",
                                                if let Some((_, who)) = inline_reply_to() {
                                                    div { class: "inline-actions",
                                                        span { class: "mute", "Replying to @{who}" }
                                                        button {
                                                            r#type: "button",
                                                            class: "gbtn sm ghost",
                                                            onclick: move |_| inline_reply_to.set(None),
                                                            "×"
                                                        }
                                                    }
                                                }
                                                div { class: "fields",
                                                    label { "line number" }
                                                    input {
                                                        r#type: "number",
                                                        placeholder: "1",
                                                        value: "{inline_line}",
                                                        oninput: move |e| inline_line.set(e.value()),
                                                    }
                                                    label { "side" }
                                                    select {
                                                        value: "{inline_side}",
                                                        onchange: move |e| inline_side.set(e.value()),
                                                        option { value: "new", "new (head)" }
                                                        option { value: "old", "old (base)" }
                                                    }
                                                }
                                                textarea {
                                                    placeholder: "Inline comment on {fp_submit} (Markdown supported)…",
                                                    value: "{inline_body}",
                                                    oninput: move |e| inline_body.set(e.value()),
                                                }
                                                div { class: "actions",
                                                    {
                                                        let rn = repo.full_name.clone();
                                                        let pid = patch_id.clone();
                                                        let fp_btn = fp_submit.clone();
                                                        let c = transport.clone();
                                                        rsx! {
                                                            button {
                                                                r#type: "button",
                                                                onclick: move |_| {
                                                                    let body = inline_body().trim().to_owned();
                                                                    if body.is_empty() {
                                                                        return;
                                                                    }
                                                                    let req = ReviewPatchReq {
                                                                        id: pid.clone(),
                                                                        verdict: "comment".to_owned(),
                                                                        body,
                                                                        path: Some(fp_btn.clone()),
                                                                        line: inline_line().trim().parse::<u32>().ok().or(Some(1)),
                                                                        side: Some(inline_side()),
                                                                        reply_to: inline_reply_to().map(|(id, _)| id),
                                                                    };
                                                                    let client = c.clone();
                                                                    let rname = rn.clone();
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.review_patch(&client, &rname, req).await {
                                                                            Ok(r) => {
                                                                                inline_body.set(String::new());
                                                                                inline_line.set(String::new());
                                                                                inline_reply_to.set(None);
                                                                                active_inline_file.set(None);
                                                                                on_flash.call(Flash::success(r.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Post inline comment"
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
        } else {
            div { class: "cols detail-cols", style: "grid-template-columns:minmax(0,1fr) 260px",
                div {
                    div { class: "timeline",
                        div { class: "tcard",
                            div { class: "th",
                                span { class: "inline-actions",
                                    b { "{patch.author}" }
                                    span { class: "mute",
                                        "proposed "
                                        if let Some(fork_path) = &patch.head_repo_path {
                                            code { "{fork_path}:{patch.head_branch}" }
                                        } else {
                                            code { "{patch.head_branch}" }
                                        }
                                        " → "
                                        code { "{patch.base_branch}" }
                                    }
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
                            {
                                let rn_pr = repo.full_name.clone();
                                let pid_pr = patch_id.clone();
                                let tr_pr = transport.clone();
                                rsx! {
                                    ReactionBar {
                                        reactions: patch.reactions.clone(),
                                        viewer: viewer.clone(),
                                        signed_in,
                                        on_toggle: move |(emoji, add): (String, bool)| {
                                            let client = tr_pr.clone();
                                            let rname = rn_pr.clone();
                                            let pid = pid_pr.clone();
                                            spawn(async move {
                                                match VecoStore::post_react_patch(
                                                    &client,
                                                    &rname,
                                                    &pid,
                                                    &ReactReq {
                                                        comment_id: None,
                                                        emoji,
                                                        add,
                                                    },
                                                )
                                                .await
                                                {
                                                    Ok(updated) => {
                                                        let mut live = store.write();
                                                        if live
                                                            .active_repo
                                                            .as_ref()
                                                            .is_some_and(|r| r.full_name == rname)
                                                        {
                                                            live.apply_patch_update(updated);
                                                        }
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                            });
                                        },
                                    }
                                }
                            }
                        }

                        for entry in timeline {
                            match entry {
                                PatchTimelineEntry::Review(r) => {
                                    let rid_rep = r.id.clone();
                                    let rauth_rep = r.author.clone();
                                    rsx! {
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
                                                    if let Some(sd) = &r.side {
                                                        Badge { label: sd.clone(), tone: StatusTone::None }
                                                    }
                                                }
                                                span { class: "inline-actions", style: "gap:6px",
                                                    span { class: "mute", "{rel_time(&r.created_at)}" }
                                                    if signed_in && !rid_rep.is_empty() {
                                                        button {
                                                            r#type: "button",
                                                            class: "gbtn sm ghost",
                                                            onclick: move |_| rev_reply_to.set(Some((rid_rep.clone(), rauth_rep.clone()))),
                                                            "Reply"
                                                        }
                                                    }
                                                }
                                            }
                                            if let Some(html) = &r.body_html {
                                                div { class: "tb prose", dangerous_inner_html: "{html}" }
                                            } else {
                                                div { class: "tb prose", "{r.body}" }
                                            }
                                        }
                                    }
                                }
                                PatchTimelineEntry::Comment(c) => {
                                    let cid = c.id.clone();
                                    let cid_edit = c.id.clone();
                                    let cid_save = c.id.clone();
                                    let cid_del = c.id.clone();
                                    let cbody_init = c.body.clone();
                                    let is_editing_this = !cid.is_empty()
                                        && editing_comment_id().as_deref() == Some(cid.as_str());
                                    let rn_save = repo.full_name.clone();
                                    let rn_del = repo.full_name.clone();
                                    let pid_save = patch_id.clone();
                                    let pid_del = patch_id.clone();
                                    let tr_save = transport.clone();
                                    let tr_del = transport.clone();
                                    rsx! {
                                        div { class: "tcard",
                                            div { class: "th",
                                                span { class: "inline-actions",
                                                    b { "{c.author}" }
                                                    span { class: "mute", "commented" }
                                                    if c.edited_at.is_some() {
                                                        span { class: "mute", "(edited)" }
                                                    }
                                                }
                                                span { class: "inline-actions", style: "gap:6px",
                                                    span { class: "mute", "{rel_time(&c.created_at)}" }
                                                    if signed_in && !cid.is_empty() {
                                                        button {
                                                            r#type: "button",
                                                            class: "gbtn sm ghost",
                                                            onclick: move |_| {
                                                                editing_comment_body.set(cbody_init.clone());
                                                                editing_comment_id.set(Some(cid_edit.clone()));
                                                            },
                                                            "Edit"
                                                        }
                                                        ConfirmButton {
                                                            label: "Delete".to_owned(),
                                                            class: "small danger".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = tr_del.clone();
                                                                let rname = rn_del.clone();
                                                                let req = EditCommentReq {
                                                                    id: pid_del.clone(),
                                                                    comment_id: cid_del.clone(),
                                                                    body: None,
                                                                };
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.edit_patch_comment(&client, &rname, req).await {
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
                                            if is_editing_this {
                                                div { class: "tb",
                                                    div { class: "stack",
                                                        textarea {
                                                            value: "{editing_comment_body}",
                                                            oninput: move |e| editing_comment_body.set(e.value()),
                                                        }
                                                        div { class: "actions",
                                                            button {
                                                                r#type: "button",
                                                                class: "small",
                                                                onclick: move |_| {
                                                                    let text = editing_comment_body().trim().to_owned();
                                                                    if text.is_empty() {
                                                                        return;
                                                                    }
                                                                    let client = tr_save.clone();
                                                                    let rname = rn_save.clone();
                                                                    let req = EditCommentReq {
                                                                        id: pid_save.clone(),
                                                                        comment_id: cid_save.clone(),
                                                                        body: Some(text),
                                                                    };
                                                                    spawn(async move {
                                                                        let mut st = store.read().clone();
                                                                        match st.edit_patch_comment(&client, &rname, req).await {
                                                                            Ok(r) => {
                                                                                editing_comment_id.set(None);
                                                                                on_flash.call(Flash::success(r.message));
                                                                            }
                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                        }
                                                                        store.set(st);
                                                                    });
                                                                },
                                                                "Save"
                                                            }
                                                            button {
                                                                r#type: "button",
                                                                class: "small ghost",
                                                                onclick: move |_| editing_comment_id.set(None),
                                                                "Cancel"
                                                            }
                                                        }
                                                    }
                                                }
                                            } else if let Some(html) = &c.body_html {
                                                div { class: "tb prose", dangerous_inner_html: "{html}" }
                                            } else {
                                                div { class: "tb prose", "{c.body}" }
                                            }
                                            if !cid.is_empty() {
                                                {
                                                    let rn_pcr = repo.full_name.clone();
                                                    let pid_pcr = patch_id.clone();
                                                    let cid_pcr = cid.clone();
                                                    let tr_pcr = transport.clone();
                                                    rsx! {
                                                        ReactionBar {
                                                            reactions: c.reactions.clone(),
                                                            viewer: viewer.clone(),
                                                            signed_in,
                                                            on_toggle: move |(emoji, add): (String, bool)| {
                                                                let client = tr_pcr.clone();
                                                                let rname = rn_pcr.clone();
                                                                let pid = pid_pcr.clone();
                                                                let comment_id = cid_pcr.clone();
                                                                spawn(async move {
                                                                    match VecoStore::post_react_patch(
                                                                        &client,
                                                                        &rname,
                                                                        &pid,
                                                                        &ReactReq {
                                                                            comment_id: Some(comment_id),
                                                                            emoji,
                                                                            add,
                                                                        },
                                                                    )
                                                                    .await
                                                                    {
                                                                        Ok(updated) => {
                                                                            let mut live = store.write();
                                                                            if live
                                                                                .active_repo
                                                                                .as_ref()
                                                                                .is_some_and(|r| r.full_name == rname)
                                                                            {
                                                                                live.apply_patch_update(updated);
                                                                            }
                                                                        }
                                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                                    }
                                                                });
                                                            },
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

                    if !patch.checks.is_empty() || !ci_runs.is_empty() || signed_in {
                        div { class: "checks-box",
                            div { class: "gbox-head",
                                span { class: "inline-actions",
                                    StatusDot { tone: if patch.checks.is_empty() { StatusTone::None } else { check_tone } }
                                    span { "CI Checks & Cast Runs" }
                                }
                                div { class: "inline-actions", style: "gap:6px",
                                    if !patch.checks.is_empty() {
                                        Badge { label: format!("{ok_checks}/{} passed", patch.checks.len()), tone: check_tone }
                                    }
                                    if signed_in {
                                        {
                                            let rn = repo.full_name.clone();
                                            let hb = if is_cross_fork {
                                                format!("refs/pull/{}/head", patch.number)
                                            } else {
                                                patch.head_branch.clone()
                                            };
                                            let rev_oid = latest_rev_oid.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        let head_b = hb.clone();
                                                        let oid = rev_oid.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.trigger_ci(&client, &rname, TriggerCiReq {
                                                                git_ref: Some(head_b.clone()),
                                                                commit: oid,
                                                            }).await {
                                                                Ok(r) => {
                                                                    let _ = st.load_ci_runs(&client, &rname, Some(&head_b)).await;
                                                                    on_flash.call(Flash::success(r.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    Icon { name: "play".to_owned(), size: 12 }
                                                    span { "Trigger CI" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if patch.checks.is_empty() && ci_runs.is_empty() {
                                div { class: "gbox-body empty", "No CI checks or Cast runs reported yet." }
                            } else {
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
                                for run in &ci_runs {
                                    {
                                        let st_low = run.status.to_ascii_lowercase();
                                        let t = match st_low.as_str() {
                                            "succeeded" | "success" | "passed" => StatusTone::Ok,
                                            "queued" | "evaluating" | "building" | "running" | "pending" => StatusTone::Warn,
                                            "cancelled" | "canceled" => StatusTone::None,
                                            _ => StatusTone::Fail,
                                        };
                                        let can_cancel = signed_in
                                            && matches!(
                                                st_low.as_str(),
                                                "queued" | "evaluating" | "building" | "running" | "pending"
                                            );
                                        let short_commit: String = run.commit.chars().take(7).collect();
                                        let rn_c = repo.full_name.clone();
                                        let run_id_c = run.id.clone();
                                        let hb_c = patch.head_branch.clone();
                                        let tr_c = transport.clone();
                                        rsx! {
                                            div { class: "issue-row",
                                                span { class: "issue-icon", StatusDot { tone: t } }
                                                div { class: "issue-main",
                                                    b { "Cast #{run.id}" }
                                                    if !short_commit.is_empty() {
                                                        " "
                                                        code { "{short_commit}" }
                                                    }
                                                    if !run.ref_name.is_empty() {
                                                        span { class: "mute", " · {run.ref_name}" }
                                                    }
                                                    if !run.started_at.is_empty() {
                                                        span { class: "mute", " · {rel_time(&run.started_at)}" }
                                                    }
                                                }
                                                div { class: "issue-meta",
                                                    Badge { label: run.status.clone(), tone: t }
                                                    if !run.url.is_empty() {
                                                        a { href: "{run.url}", target: "_blank", rel: "noreferrer noopener", "Logs" }
                                                    }
                                                    if can_cancel {
                                                        ConfirmButton {
                                                            label: "Cancel".to_owned(),
                                                            class: "small danger".to_owned(),
                                                            on_confirm: move |_| {
                                                                let client = tr_c.clone();
                                                                let rname = rn_c.clone();
                                                                let rid = run_id_c.clone();
                                                                let br = hb_c.clone();
                                                                spawn(async move {
                                                                    let mut st = store.read().clone();
                                                                    match st.cancel_ci_run(&client, &rname, &rid, Some(&br)).await {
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
                                    }
                                }
                            }
                        }
                    }

                    if let Some(rd) = readiness()
                        && (!rd.items.is_empty() || rd.require_codeowners || !rd.matched_codeowners.is_empty())
                    {
                        {
                            let show_co_row =
                                rd.require_codeowners || !rd.matched_codeowners.is_empty();
                            rsx! {
                                div { class: "gbox", style: "margin-bottom:var(--s4)",
                                    div { class: "gbox-head",
                                        span { class: "inline-actions",
                                            StatusDot { tone: if rd.ready { StatusTone::Ok } else { StatusTone::Warn } }
                                            span { "Merge Readiness" }
                                        }
                                        Badge {
                                            label: if rd.ready { "ready".to_owned() } else { "checks required".to_owned() },
                                            tone: if rd.ready { StatusTone::Ok } else { StatusTone::Warn },
                                        }
                                    }
                                    for item in rd.items.iter().filter(|it| !(show_co_row && it.key == "codeowners")) {
                                        div { class: "gbox-row",
                                            span { "{item.detail}" }
                                            Badge {
                                                label: if item.passed {
                                                    "pass".to_owned()
                                                } else if item.required {
                                                    "blocked".to_owned()
                                                } else {
                                                    "optional".to_owned()
                                                },
                                                tone: if item.passed {
                                                    StatusTone::Ok
                                                } else if item.required {
                                                    StatusTone::Fail
                                                } else {
                                                    StatusTone::None
                                                },
                                            }
                                        }
                                    }
                                    if show_co_row {
                                        div { class: "gbox-row",
                                            div { style: "display:grid;gap:4px",
                                                div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                                    b { "CODEOWNERS" }
                                                    for owner in &rd.matched_codeowners {
                                                        span { class: "codeowner-badge", "@{owner}" }
                                                    }
                                                }
                                                if rd.require_codeowners && !rd.codeowners_satisfied && !rd.missing_codeowners.is_empty() {
                                                    div { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                        "Missing approval from: {rd.missing_codeowners.join(\", \")}"
                                                    }
                                                }
                                            }
                                            if rd.require_codeowners {
                                                Badge {
                                                    label: if rd.codeowners_satisfied { "satisfied".to_owned() } else { "approval required".to_owned() },
                                                    tone: if rd.codeowners_satisfied { StatusTone::Ok } else { StatusTone::Fail },
                                                }
                                            } else {
                                                Badge { label: "advisory".to_owned(), tone: StatusTone::None }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if signed_in && is_open_or_draft {
                        div { class: "gbox", style: "margin-bottom:var(--s4)",
                            div { class: "gbox-head",
                                span { class: "inline-actions",
                                    StatusDot { tone: if is_mergeable && !is_draft { StatusTone::Ok } else if !is_mergeable { StatusTone::Fail } else { StatusTone::Warn } }
                                    span {
                                        if is_draft {
                                            "Draft patch — mark ready before merging"
                                        } else if is_mergeable {
                                            "Ready to merge"
                                        } else {
                                            "Merge conflicts detected"
                                        }
                                    }
                                }
                                span { class: "mute",
                                    if let Some(fork_path) = &patch.head_repo_path {
                                        code { "{fork_path}:{patch.head_branch}" }
                                    } else {
                                        code { "{patch.head_branch}" }
                                    }
                                    " → "
                                    code { "{patch.base_branch}" }
                                }
                            }
                            if !conflicts.is_empty() {
                                div { class: "gbox-body", style: "border-bottom:1px solid var(--line)",
                                    div { class: "mute", style: "margin-bottom:4px", "Conflicting files:" }
                                    div { class: "tag-list",
                                        for cf in &conflicts {
                                            code { "{cf}" }
                                        }
                                    }
                                }
                            }
                            div { class: "gbox-body",
                                div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap;gap:8px",
                                    div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                                        select {
                                            value: "{merge_method}",
                                            onchange: move |e| merge_method.set(e.value()),
                                            option { value: "merge", "Merge commit" }
                                            option { value: "squash", "Squash & merge" }
                                            option { value: "rebase", "Rebase & merge" }
                                        }
                                        if !is_cross_fork {
                                            label { class: "inline-actions", style: "gap:5px;font-size:var(--site-font-tiny)",
                                                input {
                                                    r#type: "checkbox",
                                                    checked: delete_branch(),
                                                    onchange: move |_| delete_branch.set(!delete_branch()),
                                                }
                                                span { "Delete head branch" }
                                            }
                                        }
                                        {
                                            let rn = repo.full_name.clone();
                                            let pid = patch_id.clone();
                                            let c = transport.clone();
                                            let can_merge = is_mergeable && !is_draft;
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "small",
                                                    disabled: !can_merge,
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        let req = MergePatchReq {
                                                            id: pid.clone(),
                                                            strategy: merge_method(),
                                                            delete_branch: !is_cross_fork && delete_branch(),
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
                                    div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                                        if !is_cross_fork {
                                            {
                                                let rn = repo.full_name.clone();
                                                let pid = patch_id.clone();
                                                let c = transport.clone();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        class: "small",
                                                        title: "Merge base branch into head branch",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let pid_async = pid.clone();
                                                            let req = UpdatePatchBranchReq {
                                                                id: pid.clone(),
                                                                rebase: false,
                                                            };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.update_patch_branch(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        let _ = st.load_patch_diff(&client, &rname, &pid_async).await;
                                                                        let _ = st.load_patch_mergeable(&client, &rname, &pid_async).await;
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        Icon { name: "refresh".to_owned(), size: 13 }
                                                        span { "Update (merge)" }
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
                                                        class: "small ghost",
                                                        title: "Rebase head branch onto base branch",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let rname = rn.clone();
                                                            let pid_async = pid.clone();
                                                            let req = UpdatePatchBranchReq {
                                                                id: pid.clone(),
                                                                rebase: true,
                                                            };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.update_patch_branch(&client, &rname, req).await {
                                                                    Ok(r) => {
                                                                        let _ = st.load_patch_diff(&client, &rname, &pid_async).await;
                                                                        let _ = st.load_patch_mergeable(&client, &rname, &pid_async).await;
                                                                        on_flash.call(Flash::success(r.message));
                                                                    }
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Update (rebase)"
                                                    }
                                                }
                                            }
                                        }
                                        {
                                            let rn = repo.full_name.clone();
                                            let pid = patch_id.clone();
                                            let c = transport.clone();
                                            let target_state = if is_draft { "open" } else { "draft" };
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "small",
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        let req = SetStateReq {
                                                            id: pid.clone(),
                                                            state: target_state.to_owned(),
                                                            reason: None,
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
                                                    if is_draft { "Ready for review" } else { "Mark as draft" }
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
                                                            reason: None,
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
                    }

                    if signed_in && patch.state == "merged" {
                        div { class: "gbox", style: "margin-bottom:var(--s4)",
                            div { class: "gbox-body",
                                div { class: "inline-actions", style: "justify-content:space-between;flex-wrap:wrap;gap:8px",
                                    span { class: "mute", "This patch has been merged. Create a revert patch to undo these changes." }
                                    div { class: "inline-actions", style: "gap:10px;flex-wrap:wrap",
                                        label { class: "inline-actions", style: "gap:5px;font-size:var(--site-font-small)",
                                            input {
                                                r#type: "checkbox",
                                                checked: revert_draft(),
                                                onchange: move |_| revert_draft.set(!revert_draft()),
                                            }
                                            span { "Open as draft" }
                                        }
                                        {
                                            let rn = repo.full_name.clone();
                                            let pid = patch_id.clone();
                                            let c = transport.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "small",
                                                    disabled: reverting(),
                                                    onclick: move |_| {
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        let pid_req = pid.clone();
                                                        let draft = revert_draft().then_some(true);
                                                        reverting.set(true);
                                                        spawn(async move {
                                                            let req = RevertPatchReq { title: None, draft };
                                                            match VecoStore::post_revert_patch(&client, &rname, &pid_req, &req).await {
                                                                Ok(created) => {
                                                                    let mut tmp = store.peek().clone();
                                                                    tmp.load_active_tab(&client).await;
                                                                    tmp.reload_active_summary(&client).await;
                                                                    {
                                                                        let mut live = store.write();
                                                                        if live.active_repo.as_ref().is_some_and(|r| r.full_name == rname) {
                                                                            live.patches = tmp.patches;
                                                                            if let Some(summary) = tmp.active_repo {
                                                                                live.active_repo = Some(summary);
                                                                            }
                                                                            if created.number > 0 {
                                                                                if let LoadState::Ready(list) = &mut live.patches
                                                                                    && !list.iter().any(|p| p.number == created.number)
                                                                                {
                                                                                    list.insert(0, created.clone());
                                                                                }
                                                                                live.active_patch_num = Some(created.number);
                                                                            }
                                                                        }
                                                                    }
                                                                    if created.number > 0 {
                                                                        on_flash.call(Flash::success(format!(
                                                                            "Opened revert patch #{}: {}",
                                                                            created.number, created.title
                                                                        )));
                                                                    } else {
                                                                        on_flash.call(Flash::success(format!(
                                                                            "Opened revert patch: {}",
                                                                            created.title
                                                                        )));
                                                                    }
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            reverting.set(false);
                                                        });
                                                    },
                                                    Icon { name: "refresh".to_owned(), size: 14 }
                                                    span { if reverting() { "Reverting…" } else { "Revert patch" } }
                                                }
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
                                                        reason: None,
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
                                    if let Some((_, who)) = rev_reply_to() {
                                        div { class: "inline-actions",
                                            span { class: "mute", "Replying to @{who}" }
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm ghost",
                                                onclick: move |_| rev_reply_to.set(None),
                                                "×"
                                            }
                                        }
                                    }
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
                                            for f in &effective_files {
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
                                        label { "side" }
                                        select {
                                            value: "{rev_side}",
                                            onchange: move |e| rev_side.set(e.value()),
                                            option { value: "new", "new (head)" }
                                            option { value: "old", "old (base)" }
                                        }
                                    }
                                    MarkdownAttachmentEditor {
                                        repo: repo.full_name.clone(),
                                        value: rev_body,
                                        placeholder: "Leave review feedback…".to_owned(),
                                        transport: transport.clone(),
                                        on_flash,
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
                                                        let has_path = !p.is_empty();
                                                        let req = ReviewPatchReq {
                                                            id: pid.clone(),
                                                            verdict: verdict(),
                                                            body,
                                                            path: has_path.then_some(p),
                                                            line: rev_line().trim().parse::<u32>().ok(),
                                                            side: has_path.then_some(rev_side()),
                                                            reply_to: rev_reply_to().map(|(id, _)| id),
                                                        };
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.review_patch(&client, &rname, req).await {
                                                                Ok(r) => {
                                                                    rev_body.set(String::new());
                                                                    rev_line.set(String::new());
                                                                    rev_reply_to.set(None);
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
                            if !suggested_reviewers.read().is_empty() {
                                div { style: "margin-top:var(--s3);padding-top:var(--s2);border-top:1px solid var(--line)",
                                    div { class: "mute", style: "font-size:var(--site-font-tiny);margin-bottom:6px", "Suggested reviewers" }
                                    div { class: "stack", style: "gap:5px",
                                        for sr in suggested_reviewers.read().iter() {
                                            div { class: "inline-actions", style: "justify-content:space-between;gap:6px",
                                                span { "{sr.username}" }
                                                if sr.is_codeowner {
                                                    span { class: "codeowner-badge", "CODEOWNER" }
                                                } else if sr.commit_count > 0 {
                                                    span { class: "mute", style: "font-size:var(--site-font-tiny)", "{sr.commit_count}c" }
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
                            span { class: "inline-actions", Icon { name: "branch".to_owned(), size: 15 } span { "Branches" } }
                        }
                        div { class: "gbox-body",
                            dl { class: "kv",
                                if let Some(fork_path) = &patch.head_repo_path {
                                    dt { "Head repo" } dd { code { "{fork_path}" } }
                                }
                                dt { "Head" } dd { code { "{patch.head_branch}" } }
                                dt { "Base" } dd { code { "{patch.base_branch}" } }
                                dt { "Mergeable" }
                                dd {
                                    Badge {
                                        label: if is_mergeable { "clean".to_owned() } else { format!("{} conflict(s)", conflicts.len().max(1)) },
                                        tone: if is_mergeable { StatusTone::Ok } else { StatusTone::Fail },
                                    }
                                }
                                dt { "Diff" } dd { "{effective_files.len()} files (+{total_add} / -{total_del})" }
                            }
                        }
                    }

                    div { class: "gbox",
                        div { class: "gbox-head",
                            span { class: "inline-actions", Icon { name: "tag".to_owned(), size: 15 } span { "Labels" } }
                        }
                        div { class: "gbox-body",
                            if patch.labels.is_empty() {
                                span { class: "mute", "None yet" }
                            } else {
                                div { class: "tag-list",
                                    for l in &patch.labels {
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
                                            let pid = patch_id.clone();
                                            let cur_labels = patch.labels.clone();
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
                                                        let req = LabelItemReq {
                                                            id: pid.clone(),
                                                            add,
                                                            remove,
                                                        };
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.label_patch(&client, &rname, req).await {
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
                            span { class: "inline-actions", Icon { name: "milestone".to_owned(), size: 15 } span { "Milestone" } }
                        }
                        div { class: "gbox-body",
                            if let Some(ms) = &patch.milestone {
                                Badge { label: ms.clone(), tone: StatusTone::None }
                            } else {
                                span { class: "mute", "No milestone" }
                            }
                            if signed_in {
                                details { class: "inline-meta-edit",
                                    summary { Icon { name: "edit".to_owned(), size: 12 } span { "Set" } }
                                    div { class: "stack meta-form",
                                        select {
                                            value: "{milestone_sel}",
                                            onchange: move |e| milestone_sel.set(e.value()),
                                            option { value: "", "No milestone" }
                                            for m in &repo.milestones {
                                                option { value: "{m.title}", "{m.title}" }
                                            }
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
                                                        let ms = Some(milestone_sel().trim().to_owned())
                                                            .filter(|s| !s.is_empty());
                                                        let req = SetMilestoneReq {
                                                            id: pid.clone(),
                                                            milestone: ms,
                                                        };
                                                        let client = c.clone();
                                                        let rname = rn.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.set_patch_milestone(&client, &rname, req).await {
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

                    if signed_in {
                        div { class: "gbox",
                            div { class: "gbox-head",
                                span { class: "inline-actions", Icon { name: "lock".to_owned(), size: 14 } span { "Moderation" } }
                            }
                            div { class: "gbox-body",
                                {
                                    let rn = repo.full_name.clone();
                                    let pid = patch_id.clone();
                                    let next_lock = !patch.locked;
                                    let c = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let rname = rn.clone();
                                                let req = SetLockReq { id: pid.clone(), locked: next_lock };
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.set_patch_lock(&client, &rname, req).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            if patch.locked { "Unlock conversation" } else { "Lock conversation" }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if !repo.private && repo.radicle_published && let Some(rid) = &repo.radicle_rid {
                        div { class: "gbox",
                            div { class: "gbox-head",
                                span { class: "inline-actions", Icon { name: "radicle".to_owned(), size: 15 } span { "Radicle Bridge" } }
                            }
                            div { class: "gbox-body",
                                dl { class: "kv",
                                    dt { "RID" } dd { code { "{short_rid(rid)}" } }
                                    dt { "Patch COB" } dd { code { "{patch_id}" } }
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
    let mut link_tag = use_signal(|| None::<String>);
    let mut link_name = use_signal(String::new);
    let mut link_url = use_signal(String::new);
    let mut link_platform = use_signal(String::new);
    let mut link_sha256 = use_signal(String::new);
    let mut link_size = use_signal(String::new);
    let mut link_ct = use_signal(String::new);
    let mut edit_tag = use_signal(|| None::<String>);
    let mut edit_title = use_signal(String::new);
    let mut edit_body = use_signal(String::new);
    let mut edit_draft = use_signal(|| false);
    let mut edit_prerelease = use_signal(|| false);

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
            div { class: "inline-actions", style: "gap:8px",
                a {
                    class: "repo-rss-btn",
                    href: "{rss_href(&repo.full_name, None)}",
                    target: "_blank",
                    rel: "noopener",
                    title: "Releases RSS feed",
                    Icon { name: "rss".to_owned(), size: 14 }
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
                        let total_assets = rel.assets.len() + rel.links.len() + 2;
                        let tag_for_link = rel.tag_name.clone();
                        let tag_for_link_btn = rel.tag_name.clone();
                        let is_link_open = link_tag().as_deref() == Some(rel.tag_name.as_str());
                        let is_edit_open = edit_tag().as_deref() == Some(rel.tag_name.as_str());
                        let tag_for_edit = rel.tag_name.clone();
                        let tag_for_edit_btn = rel.tag_name.clone();
                        let edit_init_title = rel.title.clone();
                        let edit_init_body = rel.body.clone();
                        let edit_init_draft = rel.draft;
                        let edit_init_pre = rel.prerelease;
                        let tag_for_upload = rel.tag_name.clone();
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
                                            div { class: "inline-actions", style: "gap:6px",
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm",
                                                    onclick: move |_| {
                                                        if edit_tag().as_deref() == Some(tag_for_edit_btn.as_str()) {
                                                            edit_tag.set(None);
                                                        } else {
                                                            edit_title.set(edit_init_title.clone());
                                                            edit_body.set(edit_init_body.clone());
                                                            edit_draft.set(edit_init_draft);
                                                            edit_prerelease.set(edit_init_pre);
                                                            edit_tag.set(Some(tag_for_edit_btn.clone()));
                                                        }
                                                    },
                                                    Icon { name: "edit".to_owned(), size: 13 }
                                                    span { "Edit" }
                                                }
                                                ConfirmButton {
                                                    label: "Delete".to_owned(),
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
                                    }
                                    if signed_in && is_edit_open {
                                        div { class: "gbox", style: "margin-bottom:var(--s3)",
                                            div { class: "gbox-head",
                                                span { "Edit Release {rel.tag_name}" }
                                                button { r#type: "button", class: "blob-icon-btn", onclick: move |_| edit_tag.set(None),
                                                    Icon { name: "x".to_owned(), size: 14 }
                                                }
                                            }
                                            div { class: "gbox-body",
                                                div { class: "stack",
                                                    div { class: "fields",
                                                        label { "title" }
                                                        input { value: "{edit_title}", oninput: move |e| edit_title.set(e.value()) }
                                                    }
                                                    textarea {
                                                        placeholder: "Release notes in Markdown…",
                                                        value: "{edit_body}",
                                                        oninput: move |e| edit_body.set(e.value()),
                                                    }
                                                    div { class: "options",
                                                        label { class: "choice",
                                                            input { r#type: "checkbox", checked: edit_prerelease(), onchange: move |_| edit_prerelease.set(!edit_prerelease()) }
                                                            b { "Pre-release" }
                                                            span { "mark this release as not production ready" }
                                                        }
                                                        label { class: "choice",
                                                            input { r#type: "checkbox", checked: edit_draft(), onchange: move |_| edit_draft.set(!edit_draft()) }
                                                            b { "Draft" }
                                                            span { "save without publishing publicly" }
                                                        }
                                                    }
                                                    div { class: "actions",
                                                        {
                                                            let rn_ed = repo.full_name.clone();
                                                            let tg_ed = tag_for_edit.clone();
                                                            let c_ed = transport.clone();
                                                            rsx! {
                                                                button {
                                                                    r#type: "button",
                                                                    onclick: move |_| {
                                                                        let req = EditReleaseReq {
                                                                            tag_name: tg_ed.clone(),
                                                                            title: edit_title().trim().to_owned(),
                                                                            body: edit_body(),
                                                                            draft: Some(edit_draft()),
                                                                            prerelease: Some(edit_prerelease()),
                                                                        };
                                                                        let client = c_ed.clone();
                                                                        let rname = rn_ed.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.edit_release(&client, &rname, req).await {
                                                                                Ok(r) => {
                                                                                    edit_tag.set(None);
                                                                                    on_flash.call(Flash::success(r.message));
                                                                                }
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
                                                                    },
                                                                    "Save release"
                                                                }
                                                            }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            class: "ghost",
                                                            onclick: move |_| edit_tag.set(None),
                                                            "Cancel"
                                                        }
                                                    }
                                                }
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
                                            for lk in &rel.links {
                                                {
                                                    let short_sha: String = lk.sha256.chars().take(12).collect();
                                                    let rn_dl = repo.full_name.clone();
                                                    let tg_dl = rel.tag_name.clone();
                                                    let nm_dl = lk.name.clone();
                                                    let c_dl = transport.clone();
                                                    rsx! {
                                                        div { class: "gbox-row",
                                                            div { class: "inline-actions", style: "gap:7px;flex-wrap:wrap",
                                                                a {
                                                                    class: "inline-actions",
                                                                    style: "gap:6px",
                                                                    href: "{lk.url}",
                                                                    target: "_blank",
                                                                    rel: "noreferrer noopener",
                                                                    Icon { name: "link".to_owned(), size: 14 }
                                                                    span { class: "mono", "{lk.name}" }
                                                                }
                                                                if !lk.platform.is_empty() {
                                                                    Badge { label: lk.platform.clone(), tone: StatusTone::None }
                                                                }
                                                                if !lk.sha256.is_empty() {
                                                                    span { class: "inline-actions", style: "gap:4px",
                                                                        code { class: "mute", title: "SHA-256: {lk.sha256}", "sha256:{short_sha}…" }
                                                                        CopyButton { text: lk.sha256.clone(), title: "Copy SHA-256".to_owned() }
                                                                    }
                                                                }
                                                            }
                                                            div { class: "inline-actions", style: "gap:6px",
                                                                if lk.size > 0 {
                                                                    span { class: "mute nowrap", style: "font-size:var(--site-font-tiny)", "{format_bytes(lk.size)}" }
                                                                }
                                                                if signed_in {
                                                                    ConfirmButton {
                                                                        label: "Remove".to_owned(),
                                                                        on_confirm: move |_| {
                                                                            let client = c_dl.clone();
                                                                            let rname = rn_dl.clone();
                                                                            let tg = tg_dl.clone();
                                                                            let nm = nm_dl.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.delete_release_link(&client, &rname, &tg, &nm).await {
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
                                            if signed_in {
                                                div { class: "gbox-row", style: "flex-wrap:wrap;gap:8px",
                                                    button {
                                                        r#type: "button",
                                                        class: "gbtn sm ghost",
                                                        onclick: move |_| {
                                                            if link_tag().as_deref() == Some(tag_for_link_btn.as_str()) {
                                                                link_tag.set(None);
                                                            } else {
                                                                link_tag.set(Some(tag_for_link_btn.clone()));
                                                            }
                                                        },
                                                        Icon { name: "link".to_owned(), size: 13 }
                                                        span { "Attach external link (bank binary)" }
                                                    }
                                                    {
                                                        let rn_up = repo.full_name.clone();
                                                        let tg_up = tag_for_upload.clone();
                                                        let c_up = transport.clone();
                                                        rsx! {
                                                            label { class: "gbtn sm", style: "cursor:pointer",
                                                                Icon { name: "upload".to_owned(), size: 13 }
                                                                span { "Upload binary asset" }
                                                                input {
                                                                    r#type: "file",
                                                                    style: "display:none",
                                                                    onchange: move |ev| {
                                                                        let client = c_up.clone();
                                                                        let rname = rn_up.clone();
                                                                        let tg = tg_up.clone();
                                                                        spawn(async move {
                                                                            if let Some(file) = ev.files().into_iter().next() {
                                                                                let fname = file.name();
                                                                                match file.read_bytes().await {
                                                                                    Ok(bytes) => {
                                                                                        match VecoStore::upload_release_asset_raw(&client, &rname, &tg, &fname, bytes.to_vec()).await {
                                                                                            Ok(r) => {
                                                                                                if let Ok(rels) = VecoStore::fetch_releases(&client, &rname).await {
                                                                                                    let mut st = store.write();
                                                                                                    if st.active_repo.as_ref().is_some_and(|cur| cur.full_name == rname) {
                                                                                                        st.releases = LoadState::Ready(rels);
                                                                                                    }
                                                                                                }
                                                                                                on_flash.call(Flash::success(r.message));
                                                                                            }
                                                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                        }
                                                                                    }
                                                                                    Err(_) => on_flash.call(Flash::error("Failed to read selected file")),
                                                                                }
                                                                            }
                                                                        });
                                                                    },
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        if signed_in && is_link_open {
                                            div { class: "gbox", style: "margin-top:8px",
                                                div { class: "gbox-body",
                                                    div { class: "stack",
                                                        div { class: "fields",
                                                            label { "name" }
                                                            input { placeholder: "app-linux-x86_64.tar.zst", value: "{link_name}", oninput: move |e| link_name.set(e.value()) }
                                                            label { "url" }
                                                            input { placeholder: "https://bank.example/...", value: "{link_url}", oninput: move |e| link_url.set(e.value()) }
                                                            label { "platform" }
                                                            input { placeholder: "linux-x86_64", value: "{link_platform}", oninput: move |e| link_platform.set(e.value()) }
                                                            label { "sha256" }
                                                            input { placeholder: "optional hex checksum", value: "{link_sha256}", oninput: move |e| link_sha256.set(e.value()) }
                                                            label { "size (bytes)" }
                                                            input { r#type: "number", placeholder: "0", value: "{link_size}", oninput: move |e| link_size.set(e.value()) }
                                                            label { "content type" }
                                                            input { placeholder: "application/octet-stream", value: "{link_ct}", oninput: move |e| link_ct.set(e.value()) }
                                                        }
                                                        div { class: "actions",
                                                            {
                                                                let rn_lk = repo.full_name.clone();
                                                                let tg_lk = tag_for_link.clone();
                                                                let c_lk = transport.clone();
                                                                rsx! {
                                                                    button {
                                                                        r#type: "button",
                                                                        onclick: move |_| {
                                                                            let sha_s = link_sha256().trim().to_owned();
                                                                            let ct_s = link_ct().trim().to_owned();
                                                                            let plat_s = link_platform().trim().to_owned();
                                                                            let req = CreateReleaseLinkReq {
                                                                                tag: tg_lk.clone(),
                                                                                name: link_name().trim().to_owned(),
                                                                                url: link_url().trim().to_owned(),
                                                                                sha256: (!sha_s.is_empty()).then_some(sha_s),
                                                                                size: link_size().trim().parse::<u64>().ok(),
                                                                                content_type: (!ct_s.is_empty()).then_some(ct_s),
                                                                                platform: (!plat_s.is_empty()).then_some(plat_s),
                                                                            };
                                                                            let client = c_lk.clone();
                                                                            let rname = rn_lk.clone();
                                                                            spawn(async move {
                                                                                let mut st = store.read().clone();
                                                                                match st.create_release_link(&client, &rname, req).await {
                                                                                    Ok(r) => {
                                                                                        link_name.set(String::new());
                                                                                        link_url.set(String::new());
                                                                                        link_platform.set(String::new());
                                                                                        link_sha256.set(String::new());
                                                                                        link_size.set(String::new());
                                                                                        link_ct.set(String::new());
                                                                                        link_tag.set(None);
                                                                                        on_flash.call(Flash::success(r.message));
                                                                                    }
                                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                                }
                                                                                store.set(st);
                                                                            });
                                                                        },
                                                                        "Attach link"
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
}

// ---------------------------------------------------------------------------
// Wiki and mdBook reader
// ---------------------------------------------------------------------------

fn reader_pager<'a>(
    mut entries: impl Iterator<Item = (&'a str, &'a str)>,
    current: &str,
    book: bool,
    on_open: EventHandler<String>,
) -> Element {
    let mut previous = None;
    while let Some(entry) = entries.next() {
        if entry.0 != current {
            previous = Some(entry);
            continue;
        }
        let next = entries.next();
        if previous.is_none() && next.is_none() {
            break;
        }
        return rsx! {
            nav { class: "repo-book-pagination", aria_label: if book { "Chapter navigation" } else { "Page navigation" },
                for (target, rel, label) in [(previous, "prev", "← Previous"), (next, "next", "Next →")] {
                    if let Some((slug, title)) = target {
                        {
                            let slug = slug.to_owned();
                            let caption = rsx! { span { "{label}" } strong { "{title}" } };
                            rsx! {
                                if book {
                                    a {
                                        class: "gbtn repo-book-pager {rel}", rel: "{rel}", href: "#book/{slug}",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            on_open.call(slug.clone());
                                        },
                                        {caption}
                                    }
                                } else {
                                    button {
                                        class: "gbtn repo-book-pager {rel}", r#type: "button",
                                        onclick: move |_| on_open.call(slug.clone()),
                                        {caption}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
    }
    rsx! {}
}

fn reader_toggle(mut expanded: Signal<bool>) -> Element {
    rsx! {
        button {
            class: "gbtn sm ghost repo-book-disclosure", r#type: "button",
            aria_controls: "reader-index", aria_expanded: expanded(),
            onclick: move |_| expanded.toggle(),
            if expanded() { "Hide" } else { "Browse" }
            Icon { name: "chevron-down".to_owned(), size: 14 }
        }
    }
}

fn book_item_matches(item: &BookItem, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    if matches!(item.kind.as_str(), "divider" | "part") {
        return false;
    }
    if item.title.to_ascii_lowercase().contains(filter)
        || item.slug.to_ascii_lowercase().contains(filter)
    {
        return true;
    }
    item.children.iter().any(|c| book_item_matches(c, filter))
}

fn render_book_items(
    items: &[BookItem],
    active_slug: &str,
    filter: &str,
    prefix: &str,
    collapsed: Signal<BTreeSet<String>>,
    on_open: EventHandler<String>,
) -> Element {
    let mut chapter_idx = 0usize;
    let any_has_children = items.iter().any(|it| !it.children.is_empty());
    rsx! {
        ul { class: "repo-book-items",
            for item in items {
                match item.kind.as_str() {
                    "part" | "divider" if !filter.is_empty() => rsx! {},
                    "part" => rsx! { li { class: "repo-book-part", "{item.title}" } },
                    "divider" => rsx! { li { class: "repo-book-divider", aria_hidden: "true" } },
                    "draft" => rsx! {
                        if filter.is_empty() || item.title.to_ascii_lowercase().contains(filter) {
                            li {
                                span { class: "repo-book-draft", "{item.title}" }
                            }
                        }
                    },
                    _ => {
                        chapter_idx += 1;
                        let num_label = if prefix.is_empty() {
                            format!("{chapter_idx}.")
                        } else {
                            format!("{prefix}{chapter_idx}.")
                        };
                        if book_item_matches(item, filter) {
                            let is_on = !item.slug.is_empty() && item.slug == active_slug;
                            let sl = item.slug.clone();
                            let children = item.children.clone();
                            let has_children = !children.is_empty();
                            let toggle_key = if sl.is_empty() { item.title.clone() } else { sl.clone() };
                            let is_collapsed =
                                filter.is_empty() && collapsed.read().contains(&toggle_key);
                            let mut col_sig = collapsed;
                            let tk = toggle_key.clone();
                            let next_prefix = num_label.clone();
                            rsx! {
                                li {
                                    div { class: "repo-book-row-wrap",
                                        if has_children {
                                            button {
                                                r#type: "button",
                                                class: "repo-book-toggle",
                                                aria_label: "Toggle {item.title}",
                                                aria_expanded: !is_collapsed,
                                                onclick: move |_| {
                                                    let mut set = col_sig.write();
                                                    if set.contains(&tk) {
                                                        set.remove(&tk);
                                                    } else {
                                                        set.insert(tk.clone());
                                                    }
                                                },
                                                Icon { name: "chevron-right".to_owned(), size: 14 }
                                            }
                                        } else if any_has_children {
                                            span { class: "repo-book-toggle-spacer", aria_hidden: "true" }
                                        }
                                        a {
                                            class: if is_on { "repo-book-row on" } else { "repo-book-row" },
                                            aria_current: is_on.then_some("page"),
                                            href: "#book/{sl}",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                if !sl.is_empty() {
                                                    on_open.call(sl.clone());
                                                }
                                            },
                                            span { class: "repo-book-num", "{num_label}" }
                                            span { "{item.title}" }
                                        }
                                    }
                                    if has_children && !is_collapsed {
                                        {render_book_items(&children, active_slug, filter, &next_prefix, collapsed, on_open)}
                                    }
                                }
                            }
                        } else {
                            rsx! {}
                        }
                    }
                }
            }
        }
    }
}

fn scroll_to_anchor_or_top(anchor: Option<&str>) {
    halo_plugin::kit::scroll_to_element_or_top(anchor);
}

#[component]
fn WikiSection(
    repo: GitRepoSummary,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let current = store.read().clone();
    let pages = current.wiki.data().cloned().unwrap_or_default();
    let book_opt = current.book.clone();
    let chapter_opt = current.book_chapter.clone();
    let search_hits = current.book_search_hits.clone();
    let mut force_wiki = use_signal(|| false);
    let mut expanded = use_signal(|| false);
    let mut book_filter = use_signal(String::new);
    let mut searching = use_signal(|| false);
    let collapsed = use_signal(BTreeSet::<String>::new);
    let mut active_slug = use_signal(String::new);
    let mut show_edit = use_signal(|| false);
    let mut show_history = use_signal(|| false);
    let mut history_refresh_tick = use_signal(|| 0u64);
    let mut edit_preview_tab = use_signal(|| false);
    let mut preview_html = use_signal(String::new);
    let mut slug_in = use_signal(|| "home".to_owned());
    let mut title_in = use_signal(|| "Home".to_owned());
    let mut content_in = use_signal(String::new);
    let mut chapter_editing = use_signal(|| false);
    let mut chapter_draft = use_signal(String::new);
    let mut chapter_commit_msg = use_signal(String::new);
    let mut chapter_preview_tab = use_signal(|| false);
    let mut chapter_preview_html = use_signal(String::new);

    // CSP-safe interception for relative chapter links (`data-book-slug`) and blob links (`data-repo-blob`).
    let mut link_nav_req = use_signal(|| Option::<(String, String)>::None);
    let mut blob_nav_req = use_signal(|| Option::<String>::None);
    let mut link_bound = use_signal(|| false);
    use_effect(move || {
        if link_bound() {
            return;
        }
        link_bound.set(true);
        halo_plugin::kit::bind_book_link_clicks(move |kind, target, frag| {
            if kind == "book" {
                link_nav_req.set(Some((target.to_owned(), frag.to_owned())));
            } else if kind == "blob" {
                blob_nav_req.set(Some(target.to_owned()));
            }
        });
    });

    // Execute in-app relative chapter link navigation inside Dioxus scope.
    let rn_link = repo.full_name.clone();
    let c_link = transport.clone();
    use_effect(move || {
        let req = link_nav_req.read().clone();
        if let Some((slug, frag)) = req {
            link_nav_req.set(None);
            expanded.set(false);
            let client = c_link.clone();
            let rname = rn_link.clone();
            let rref = store.read().active_ref.clone();
            spawn(async move {
                let mut st = store.read().clone();
                if let Err(e) = st
                    .load_book_chapter(&client, &rname, rref.as_deref(), &slug)
                    .await
                {
                    on_flash.call(Flash::error(e.message));
                } else {
                    store.set(st);
                    scroll_to_anchor_or_top((!frag.is_empty()).then_some(frag.as_str()));
                }
            });
        }
    });

    // Execute in-app relative blob link navigation inside Dioxus scope.
    let rn_blob = repo.full_name.clone();
    let c_blob = transport.clone();
    use_effect(move || {
        let req = blob_nav_req.read().clone();
        if let Some(path) = req {
            blob_nav_req.set(None);
            let client = c_blob.clone();
            let rname = rn_blob.clone();
            let rref = store.read().active_ref.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.active_tab = RepoTab::Code;
                if let Ok(b) = st.fetch_blob(&client, &rname, rref.as_deref(), &path).await {
                    st.blob = Some(b);
                }
                store.set(st);
            });
        }
    });

    // Handle Left / Right keyboard navigation between Prev and Next book chapters.
    let rn_key = repo.full_name.clone();
    let c_key = transport.clone();
    use_effect(move || {
        let Some(mut nav_ctx) = try_consume_context::<BookKeyNav>() else {
            return;
        };
        let dir = *nav_ctx.0.read();
        if dir == 0 {
            return;
        }
        nav_ctx.0.set(0);
        if force_wiki() || chapter_editing() {
            return;
        }
        let target_slug = {
            let st = store.read();
            let Some(book) = &st.book else {
                return;
            };
            let cur = st
                .book_chapter
                .as_ref()
                .map(|c| c.slug.as_str())
                .unwrap_or("");
            let idx = book.flat.iter().position(|e| e.slug == cur).unwrap_or(0);
            if dir < 0 {
                idx.checked_sub(1)
                    .and_then(|i| book.flat.get(i))
                    .map(|e| e.slug.clone())
            } else {
                book.flat.get(idx + 1).map(|e| e.slug.clone())
            }
        };
        if let Some(slug) = target_slug {
            let client = c_key.clone();
            let rname = rn_key.clone();
            let rref = store.read().active_ref.clone();
            spawn(async move {
                let mut st = store.read().clone();
                if st
                    .load_book_chapter(&client, &rname, rref.as_deref(), &slug)
                    .await
                    .is_ok()
                {
                    store.set(st);
                    scroll_to_anchor_or_top(None);
                }
            });
        }
    });

    if let Some(book) = book_opt.clone()
        && !force_wiki()
    {
        let active_ch_slug = chapter_opt
            .as_ref()
            .map(|c| c.slug.clone())
            .or_else(|| book.flat.first().map(|e| e.slug.clone()))
            .unwrap_or_default();
        let f_low = book_filter().trim().to_ascii_lowercase();

        let open_chapter = {
            let rn = repo.full_name.clone();
            let rf = current.active_ref.clone();
            let c = transport.clone();
            EventHandler::new(move |slug: String| {
                chapter_editing.set(false);
                expanded.set(false);
                let client = c.clone();
                let rname = rn.clone();
                let rref = rf.clone();
                spawn(async move {
                    let mut st = store.read().clone();
                    if let Err(e) = st
                        .load_book_chapter(&client, &rname, rref.as_deref(), &slug)
                        .await
                    {
                        on_flash.call(Flash::error(e.message));
                    } else {
                        store.set(st);
                        scroll_to_anchor_or_top(None);
                    }
                });
            })
        };

        return rsx! {
            div { class: "repo-book",
                aside { class: "repo-book-sidebar",
                    div { class: "repo-book-name",
                        Icon { name: "book".to_owned(), size: 15 }
                        span { class: "repo-book-title", "{book.title}" }
                        if !book.source_kind.is_empty() {
                            Badge { label: book.source_kind.clone(), tone: StatusTone::None }
                        }
                        {reader_toggle(expanded)}
                    }
                    div { class: "repo-book-index", id: "reader-index",
                        if !book.description.is_empty() {
                            p { class: "repo-book-desc", "{book.description}" }
                        }
                        div { class: "repo-book-search-box",
                            {
                                let rn_s = repo.full_name.clone();
                                let rf_s = current.active_ref.clone();
                                let c_s = transport.clone();
                                rsx! {
                                    input {
                                        r#type: "search",
                                        class: "repo-book-filter",
                                        aria_label: "Search chapters and content",
                                        placeholder: "Search this book…",
                                        value: "{book_filter}",
                                        oninput: move |e| {
                                            let v = e.value();
                                            book_filter.set(v.clone());
                                            store.write().book_search_hits.clear();
                                            searching.set(v.trim().len() >= 2);
                                            if !searching() {
                                                return;
                                            }
                                            let client = c_s.clone();
                                            let rname = rn_s.clone();
                                            let rref = rf_s.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                st.search_book(&client, &rname, rref.as_deref(), &v).await;
                                                if *book_filter.peek() == v {
                                                    searching.set(false);
                                                    store.write().book_search_hits = st.book_search_hits;
                                                }
                                            });
                                        },
                                    }
                                }
                            }
                        }
                        nav { class: "repo-book-chapters", aria_label: "Chapters",
                            if f_low.len() >= 2 && !search_hits.is_empty() {
                                div { class: "repo-book-hits",
                                    div { class: "repo-book-hits-head", "{search_hits.len()} content matches" }
                                    for hit in search_hits.iter().take(10) {
                                        {
                                            let sl = hit.slug.clone();
                                            let hid = hit.heading_id.clone().unwrap_or_default();
                                            rsx! {
                                                a {
                                                    class: "gbtn repo-book-hit",
                                                    href: "#book/{sl}",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        link_nav_req.set(Some((sl.clone(), hid.clone())));
                                                    },
                                                    strong { "{hit.title}" }
                                                    span { class: "mute", "{hit.snippet}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !f_low.is_empty() && search_hits.is_empty() && !book.items.iter().any(|it| book_item_matches(it, &f_low)) {
                                div { class: "repo-book-empty", role: "status",
                                    if searching() { "Searching…" } else { "No matching chapters" }
                                }
                            } else {
                                {render_book_items(&book.items, &active_ch_slug, &f_low, "", collapsed, open_chapter)}
                            }
                        }
                        if !pages.is_empty() || signed_in {
                            div { class: "repo-book-switch",
                                button {
                                    r#type: "button",
                                    class: "gbtn sm ghost",
                                    onclick: move |_| {
                                        expanded.set(false);
                                        force_wiki.set(true);
                                    },
                                    Icon { name: "file-text".to_owned(), size: 13 }
                                    span { "Wiki pages ({pages.len()})" }
                                }
                            }
                        }
                    }
                }

                div { class: "repo-book-page",
                    if let Some(ch) = chapter_opt.clone() {
                        div { class: "gbox",
                            div { class: "gbox-head repo-book-head",
                                div { class: "repo-book-crumbs",
                                    if ch.breadcrumbs.len() > 1 {
                                        for (bi, crumb) in ch.breadcrumbs.iter().enumerate() {
                                            if bi > 0 {
                                                span { class: "mute", " / " }
                                            }
                                            if bi + 1 == ch.breadcrumbs.len() {
                                                strong { "{crumb}" }
                                            } else {
                                                span { class: "mute", "{crumb}" }
                                            }
                                        }
                                    } else {
                                        strong { "{ch.title}" }
                                    }
                                    span { class: "repo-book-meta mute",
                                        "{ch.reading_mins} min read · {ch.word_count} words"
                                    }
                                }
                                div { class: "inline-actions", style: "gap:6px",
                                    if signed_in {
                                        {
                                            let raw_md = ch.raw_markdown.clone();
                                            let ch_title = ch.title.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: if chapter_editing() { "gbtn sm primary" } else { "gbtn sm" },
                                                    onclick: move |_| {
                                                        if !chapter_editing() {
                                                            chapter_draft.set(raw_md.clone());
                                                            chapter_commit_msg.set(format!("docs: update {ch_title}"));
                                                            chapter_preview_tab.set(false);
                                                            chapter_editing.set(true);
                                                        } else {
                                                            chapter_editing.set(false);
                                                        }
                                                    },
                                                    Icon { name: "edit".to_owned(), size: 13 }
                                                    span { if chapter_editing() { "Close editor" } else { "Edit" } }
                                                }
                                            }
                                        }
                                    }
                                    {
                                        let rn = repo.full_name.clone();
                                        let rf = current.active_ref.clone();
                                        let cp = ch.path.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm ghost",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let rname = rn.clone();
                                                    let rref = rf.clone();
                                                    let path = cp.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        st.active_tab = RepoTab::Code;
                                                        if let Ok(b) = st.fetch_blob(&client, &rname, rref.as_deref(), &path).await {
                                                            st.blob = Some(b);
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                Icon { name: "code".to_owned(), size: 13 }
                                                code { "{ch.path}" }
                                            }
                                        }
                                    }
                                }
                            }

                            if signed_in && chapter_editing() {
                                div { class: "gbox-body repo-book-editor",
                                    div { class: "editor-mode-bar",
                                        button {
                                            r#type: "button",
                                            class: if !chapter_preview_tab() { "gbtn sm primary" } else { "gbtn sm ghost" },
                                            onclick: move |_| chapter_preview_tab.set(false),
                                            "Write"
                                        }
                                        {
                                            let c_prev = transport.clone();
                                            let rn_prev = repo.full_name.clone();
                                            let rf_prev = current.active_ref.clone();
                                            let cdir = ch.path.rsplit_once('/').map(|(d, _)| d.to_owned());
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: if chapter_preview_tab() { "gbtn sm primary" } else { "gbtn sm ghost" },
                                                    onclick: move |_| {
                                                        chapter_preview_tab.set(true);
                                                        let client = c_prev.clone();
                                                        let req = MarkdownPreviewReq {
                                                            content: chapter_draft(),
                                                            repo: Some(rn_prev.clone()),
                                                            git_ref: rf_prev.clone(),
                                                            current_dir: cdir.clone(),
                                                        };
                                                        spawn(async move {
                                                            let st = store.read().clone();
                                                            if let Ok(resp) = st.preview_markdown(&client, &req).await {
                                                                chapter_preview_html.set(resp.html);
                                                            }
                                                        });
                                                    },
                                                    "Preview"
                                                }
                                            }
                                        }
                                    }
                                    if chapter_preview_tab() {
                                        article {
                                            class: "prose repo-book-article",
                                            dangerous_inner_html: "{chapter_preview_html}"
                                        }
                                    } else {
                                        textarea {
                                            rows: 18,
                                            class: "md-editor-area",
                                            value: "{chapter_draft}",
                                            oninput: move |e| chapter_draft.set(e.value()),
                                        }
                                    }
                                    div { class: "editor-commit-row",
                                        input {
                                            placeholder: "Commit message…",
                                            value: "{chapter_commit_msg}",
                                            oninput: move |e| chapter_commit_msg.set(e.value()),
                                        }
                                        {
                                            let c_save = transport.clone();
                                            let rn_save = repo.full_name.clone();
                                            let br_save = current
                                                .active_ref
                                                .clone()
                                                .unwrap_or_else(|| repo.default_branch.clone());
                                            let path_save = ch.path.clone();
                                            let slug_save = ch.slug.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "gbtn sm primary",
                                                    onclick: move |_| {
                                                        let msg = chapter_commit_msg().trim().to_owned();
                                                        let req = SaveFileReq {
                                                            branch: br_save.clone(),
                                                            path: path_save.clone(),
                                                            content: chapter_draft(),
                                                            message: if msg.is_empty() {
                                                                format!("docs: edit {path_save}")
                                                            } else {
                                                                msg
                                                            },
                                                        };
                                                        let client = c_save.clone();
                                                        let rname = rn_save.clone();
                                                        let br = br_save.clone();
                                                        let slug = slug_save.clone();
                                                        spawn(async move {
                                                            let mut st = store.read().clone();
                                                            match st.save_file(&client, &rname, req).await {
                                                                Ok(res) => {
                                                                    let _ = st.load_book_chapter(&client, &rname, Some(&br), &slug).await;
                                                                    chapter_editing.set(false);
                                                                    on_flash.call(Flash::success(res.message));
                                                                }
                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                            }
                                                            store.set(st);
                                                        });
                                                    },
                                                    "Commit chapter"
                                                }
                                            }
                                        }
                                    }
                                }
                            } else {
                                article {
                                    class: "gbox-body repo-book-article prose",
                                    dangerous_inner_html: "{ch.html}"
                                }
                            }
                        }
                    } else {
                        div { class: "gbox", div { class: "gbox-body empty", "Loading chapter…" } }
                    }

                    if !chapter_editing() {
                        {reader_pager(book.flat.iter().map(|p| (p.slug.as_str(), p.title.as_str())), &active_ch_slug, true, open_chapter)}
                    }
                }
            }
        };
    }

    let selected = pages
        .iter()
        .find(|p| p.slug == active_slug())
        .or_else(|| pages.first())
        .cloned();
    let open_page = EventHandler::new(move |slug: String| {
        active_slug.set(slug);
        expanded.set(false);
        scroll_to_anchor_or_top(None);
    });
    let mut wiki_groups: BTreeMap<String, Vec<&crate::protocol::WikiPage>> = BTreeMap::new();
    for p in &pages {
        let grp = p
            .slug
            .rsplit_once('/')
            .map(|(g, _)| g.to_owned())
            .unwrap_or_default();
        wiki_groups.entry(grp).or_default().push(p);
    }

    rsx! {
        div { class: "toolbar",
            div { class: "inline-actions", style: "gap:10px",
                span { class: "mute",
                    if pages.len() == 1 { "1 wiki page" } else { "{pages.len()} wiki pages" }
                }
                if let Some(book) = &book_opt {
                    button {
                        r#type: "button",
                        class: "gbtn sm",
                        onclick: move |_| { expanded.set(false); force_wiki.set(false); },
                        Icon { name: "book".to_owned(), size: 13 }
                        span { "Back to {book.title}" }
                    }
                }
            }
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
                                edit_preview_tab.set(false);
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
                            label { "slug (supports folders like guide/setup)" }
                            input { placeholder: "home", value: "{slug_in}", oninput: move |e| slug_in.set(e.value()) }
                            label { "title" }
                            input { placeholder: "Home", value: "{title_in}", oninput: move |e| title_in.set(e.value()) }
                        }
                        div { class: "editor-mode-bar",
                            button {
                                r#type: "button",
                                class: if !edit_preview_tab() { "gbtn sm primary" } else { "gbtn sm ghost" },
                                onclick: move |_| edit_preview_tab.set(false),
                                "Write"
                            }
                            {
                                let c_wp = transport.clone();
                                let rn_wp = repo.full_name.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: if edit_preview_tab() { "gbtn sm primary" } else { "gbtn sm ghost" },
                                        onclick: move |_| {
                                            edit_preview_tab.set(true);
                                            let client = c_wp.clone();
                                            let req = MarkdownPreviewReq {
                                                content: content_in(),
                                                repo: Some(rn_wp.clone()),
                                                git_ref: None,
                                                current_dir: None,
                                            };
                                            spawn(async move {
                                                let st = store.read().clone();
                                                if let Ok(resp) = st.preview_markdown(&client, &req).await {
                                                    preview_html.set(resp.html);
                                                }
                                            });
                                        },
                                        "Preview"
                                    }
                                }
                            }
                        }
                        if edit_preview_tab() {
                            article { class: "prose repo-book-article", dangerous_inner_html: "{preview_html}" }
                        } else {
                            MarkdownAttachmentEditor {
                                repo: repo.full_name.clone(),
                                value: content_in,
                                placeholder: "Write wiki Markdown…".to_owned(),
                                rows: Some(14),
                                textarea_class: "md-editor-area".to_owned(),
                                transport: transport.clone(),
                                on_flash,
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
                                                        history_refresh_tick.set(history_refresh_tick() + 1);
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
                        span { class: "repo-book-title", "Wiki pages" }
                        {reader_toggle(expanded)}
                    }
                    nav { class: "repo-book-index repo-book-chapters", id: "reader-index", aria_label: "Wiki pages",
                        ul { class: "repo-book-items",
                            for (grp, grp_pages) in &wiki_groups {
                                if !grp.is_empty() {
                                    li { class: "repo-book-part", "{grp}" }
                                }
                                for p in grp_pages {
                                    {
                                        let is_on = selected.as_ref().is_some_and(|s| s.slug == p.slug);
                                        let sl = p.slug.clone();
                                        rsx! {
                                            li {
                                                a {
                                                    class: if is_on { "repo-book-row on" } else { "repo-book-row" },
                                                    aria_current: is_on.then_some("page"),
                                                    href: "#",
                                                    onclick: move |e| {
                                                        e.prevent_default();
                                                        open_page.call(sl.clone());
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
                }

                div { class: "repo-book-page",
                    if let Some(sel) = selected.clone() {
                        div { class: "gbox",
                            div { class: "gbox-head repo-book-head",
                                div { class: "repo-book-crumbs",
                                    strong { "{sel.title}" }
                                    if sel.word_count > 0 {
                                        span { class: "repo-book-meta mute", "{sel.reading_mins} min read · {sel.word_count} words" }
                                    }
                                }
                                div { class: "inline-actions", style: "gap:6px",
                                    button {
                                        r#type: "button",
                                        class: if show_history() { "gbtn sm primary" } else { "gbtn sm" },
                                        onclick: move |_| show_history.set(!show_history()),
                                        Icon { name: "history".to_owned(), size: 13 }
                                        span { "History" }
                                    }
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
                            }
                            if show_history() {
                                for hist_key in [format!("{}:{}", repo.full_name, sel.slug)] {
                                    WikiHistoryDrawer {
                                        key: "{hist_key}",
                                        repo: repo.full_name.clone(),
                                        slug: sel.slug.clone(),
                                        refresh_tick: history_refresh_tick(),
                                        transport: transport.clone(),
                                        on_close: move |_| show_history.set(false),
                                    }
                                }
                            }
                            if let Some(html) = &sel.html {
                                article { class: "gbox-body repo-book-article prose", dangerous_inner_html: "{html}" }
                            } else {
                                article { class: "gbox-body repo-book-article prose", "{sel.content}" }
                            }
                        }
                        if !show_edit() {
                            {reader_pager(wiki_groups.values().flatten().map(|p| (p.slug.as_str(), p.title.as_str())), &sel.slug, false, open_page)}
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn WikiHistoryDrawer(
    repo: String,
    slug: String,
    refresh_tick: u64,
    transport: BrowserTransport,
    on_close: EventHandler<()>,
) -> Element {
    let mut history_state = use_signal(|| LoadState::<WikiHistoryResponse>::Loading);
    let mut selected_oid = use_signal(|| None::<String>);
    let mut req_seq = use_signal(|| 0u64);

    {
        let client = transport.clone();
        use_effect(use_reactive(
            (&repo, &slug, &refresh_tick),
            move |(rname, sl, _tick)| {
                let oid = selected_oid();
                let seq = *req_seq.peek() + 1;
                req_seq.set(seq);
                let c = client.clone();
                history_state.set(LoadState::Loading);
                spawn(async move {
                    match VecoStore::fetch_wiki_history(&c, &rname, &sl, Some(30), oid.as_deref())
                        .await
                    {
                        Ok(resp) => {
                            if *req_seq.peek() == seq {
                                history_state.set(LoadState::Ready(resp));
                            }
                        }
                        Err(e) => {
                            if *req_seq.peek() == seq {
                                history_state.set(LoadState::Error(e));
                            }
                        }
                    }
                });
            },
        ));
    }

    rsx! {
        div { class: "wiki-history-drawer",
            div { class: "wiki-history-head",
                span { class: "inline-actions", style: "gap:6px",
                    Icon { name: "history".to_owned(), size: 14 }
                    strong { "Revision history" }
                    code { "{slug}" }
                }
                button {
                    r#type: "button",
                    class: "blob-icon-btn",
                    title: "Close revision history",
                    onclick: move |_| on_close.call(()),
                    Icon { name: "x".to_owned(), size: 14 }
                }
            }
            match history_state() {
                LoadState::Loading | LoadState::Idle => rsx! {
                    div { class: "gbox-body empty", "Loading wiki revision history…" }
                },
                LoadState::Error(e) => rsx! {
                    div { class: "gbox-body empty", "{e.message}" }
                },
                LoadState::Ready(resp) => rsx! {
                    if resp.commits.is_empty() {
                        div { class: "gbox-body empty", "No revisions recorded for this page yet." }
                    } else {
                        div { class: "wiki-history-list",
                            for commit in &resp.commits {
                                {
                                    let oid_click = commit.oid.clone();
                                    let is_selected = selected_oid().as_deref() == Some(commit.oid.as_str());
                                    let short = if commit.short_oid.is_empty() {
                                        commit.oid.chars().take(7).collect::<String>()
                                    } else {
                                        commit.short_oid.clone()
                                    };
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if is_selected { "wiki-history-row on" } else { "wiki-history-row" },
                                            onclick: move |_| {
                                                if selected_oid().as_deref() == Some(oid_click.as_str()) {
                                                    selected_oid.set(None);
                                                } else {
                                                    selected_oid.set(Some(oid_click.clone()));
                                                }
                                            },
                                            span { class: "commit-sha", "{short}" }
                                            span { class: "wiki-history-subject", "{commit.subject}" }
                                            span { class: "mute", style: "font-size:var(--site-font-tiny);white-space:nowrap",
                                                if !commit.author_name.is_empty() {
                                                    "{commit.author_name} · "
                                                }
                                                "{rel_time(&commit.authored_at)}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(diff) = &resp.diff {
                            div { class: "wiki-history-diff",
                                div { class: "wiki-history-diff-head",
                                    span { class: "inline-actions", style: "gap:6px",
                                        span { class: "commit-sha", "{diff.oid.chars().take(10).collect::<String>()}" }
                                        strong { "{diff.subject}" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm ghost",
                                        onclick: move |_| selected_oid.set(None),
                                        "Hide diff"
                                    }
                                }
                                if diff.files.is_empty() {
                                    div { class: "gbox-body mute", "No diff content for this revision." }
                                } else {
                                    for file in &diff.files {
                                        div { class: "diff-card",
                                            div { class: "diff-head",
                                                span { class: "inline-actions", style: "gap:6px",
                                                    code { "{file.path}" }
                                                    Badge { label: file.status.clone(), tone: StatusTone::None }
                                                }
                                                span { class: "inline-actions", style: "gap:6px",
                                                    span { class: "diff-stat-add", "+{file.additions}" }
                                                    span { class: "diff-stat-del", "-{file.deletions}" }
                                                }
                                            }
                                            if file.patch.is_empty() {
                                                div { class: "gbox-body mute", "No text diff available." }
                                            } else {
                                                {render_diff_table(&file.patch, Some(&file.path), false)}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_patch(number: u64, cid: &str, parent: Option<&str>) -> GitPatch {
        GitPatch {
            number,
            change_id: Some(cid.to_owned()),
            stack_parent_change_id: parent.map(str::to_owned),
            ..Default::default()
        }
    }

    #[test]
    fn sort_stack_topologically_follows_merge_order_and_handles_cycles() {
        let patches = vec![
            mk_patch(2, "child", Some("root")),
            mk_patch(5, "grandchild", Some("child")),
            mk_patch(10, "root", None),
        ];
        let ordered = sort_stack_topologically(&patches);
        let nums: Vec<u64> = ordered.iter().map(|p| p.number).collect();
        assert_eq!(nums, vec![10, 2, 5]);

        let cyclic = vec![
            mk_patch(3, "a", Some("b")),
            mk_patch(1, "b", Some("a")),
            mk_patch(4, "root", None),
        ];
        let cyc_ordered = sort_stack_topologically(&cyclic);
        let cyc_nums: Vec<u64> = cyc_ordered.iter().map(|p| p.number).collect();
        assert_eq!(cyc_nums, vec![4, 1, 3]);

        // Parent-linked stack without stack_id collects connected chain and excludes unrelated patches
        let mut all = patches.clone();
        all.push(mk_patch(99, "unrelated", None));
        let collected = collect_patch_stack(&all, &patches[0]);
        let col_nums: Vec<u64> = collected.iter().map(|p| p.number).collect();
        assert_eq!(col_nums, vec![10, 2, 5]);
    }
}

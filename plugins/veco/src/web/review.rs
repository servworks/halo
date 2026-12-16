use super::render_diff_table;
use crate::protocol::PatchFileDiff;
use crate::source::blob_path;
use dioxus::prelude::*;
use halo_plugin::kit::{Icon, TreeToggle, copy_with_feedback};
use halo_protocol::Flash;
use std::collections::BTreeSet;

fn session() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok()?
}

fn restore(key: &str) -> Option<BTreeSet<String>> {
    let saved = session()?.get_item(key).ok()??;
    serde_json::from_str(&saved).ok()
}

#[component]
pub(super) fn DiffReview(
    repo: String,
    revision: String,
    files: Vec<PatchFileDiff>,
    #[props(default)] remember: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let key = format!("veco:review:{repo}:{revision}");
    let mut viewed = use_signal(|| {
        let saved = remember
            .then(|| restore(&key))
            .flatten()
            .unwrap_or_default();
        files
            .iter()
            .filter(|f| saved.contains(&f.path))
            .map(|f| f.path.clone())
            .collect::<BTreeSet<_>>()
    });
    let mut collapsed = use_signal(|| viewed.peek().clone());
    let mut split = use_signal(|| false);
    let mut remaining = use_signal(|| false);
    let mut tree_open = use_signal(|| false);
    let mut filter = use_signal(String::new);
    let mut selected = use_signal(|| None::<String>);
    use_effect(move || {
        if remember && let Some(storage) = session() {
            if viewed.read().is_empty() {
                let _ = storage.remove_item(&key);
            } else if let Ok(value) = serde_json::to_string(&*viewed.read()) {
                let _ = storage.set_item(&key, &value);
            }
        }
    });
    let done = viewed.read().len();
    let total = files.len();
    let percent = 100 * done / total.max(1);
    let query = filter.read().trim().to_lowercase();
    let matches: Vec<_> = files
        .iter()
        .filter(|file| {
            (!remaining() || !viewed.read().contains(&file.path))
                && (query.is_empty()
                    || file.path.to_lowercase().contains(&query)
                    || file.patch.to_lowercase().contains(&query))
        })
        .collect();
    let paths = matches
        .iter()
        .map(|f| f.path.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let all_paths: BTreeSet<_> = files.iter().map(|f| f.path.clone()).collect();
    let clear = move |_| {
        selected.set(None);
        filter.set(String::new());
        remaining.set(false);
    };
    rsx! {
        div { class: "review-tools",
            div { class: "review-status",
                span { class: "review-progress", role: "status",
                    title: if remember { "Progress saved in this tab" } else { "Progress for this comparison" },
                    span { class: "meter", i { style: "width:{percent}%" } }
                    "{done}/{total} viewed"
                }
                button { r#type: "button", class: if remaining() {"fpill on"} else {"fpill"},
                    aria_pressed: remaining(), onclick: move |_| {selected.set(None);remaining.toggle();},
                    "Unviewed ({total-done})"
                }
                if done>0 {
                    button { r#type: "button", class: "gbtn sm ghost", title: "Clear review progress",
                        onclick: move |_| {viewed.write().clear();collapsed.write().clear();}, "Reset" }
                }
            }
            div { class: "inline-actions",
                button { r#type: "button", class: "gbtn sm ghost", disabled: paths.is_empty(),
                    title: "Copy matching file paths", onclick: move |_| copy_with_feedback(&paths,on_flash,"Paths copied"), "Copy paths" }
                button { r#type: "button", class: "gbtn sm ghost", onclick: move |_| collapsed.write().clear(), "Expand all" }
                button { r#type: "button", class: "gbtn sm ghost", onclick: move |_| collapsed.set(all_paths.clone()), "Collapse all" }
                div { class: "blob-btn-group", role: "group", aria_label: "Diff layout",
                    for (side_by_side, icon, title) in [(false,"list","Unified diff"),(true,"split","Split diff")] {
                        button { r#type:"button", class: if split()==side_by_side {"on"} else {""},
                            title, aria_pressed: split()==side_by_side, onclick: move |_| split.set(side_by_side),
                            Icon { name:icon.to_owned(), size:14 }
                        }
                    }
                }
            }
        }
        div { class: "repo-tree-layout",
            aside { class: "tree-sidebar", aria_label: "Changed files",
                TreeToggle { expanded: tree_open, label: format!("Changed files ({})",matches.len()), current: selected().unwrap_or_default() }
                div { class: "tree-head",
                    Icon { name:"file-diff".to_owned(),size:14 }
                    "Changed files ({matches.len()})"
                }
                input { class: "tree-filter", r#type:"search", aria_label:"Filter changed files",
                    placeholder:"Find path or diff text…", value: "{filter}",
                    oninput: move |e| {selected.set(None);filter.set(e.value());}
                }
                ul { class: "tree-list",
                    for file in &matches {
                        {
                            let path = file.path.clone();
                            let active = selected.read().as_ref()==Some(&path);
                            let kind = if viewed.read().contains(&path) {"viewed"} else if file.deletions==0 {"add"} else if file.additions==0 {"del"} else {"mod"};
                            rsx! {
                                li {
                                    a { class: if active {"tree-file diff-side-file active"} else {"tree-file diff-side-file"},
                                        href:"#", title:"{file.path}",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            tree_open.set(false);
                                            selected.set((!active).then(||path.clone()));
                                        },
                                        if kind=="viewed" { Icon { name:"check".to_owned(),size:14 } }
                                        else { span { class:"diff-mod-dot {kind}" } }
                                        span { "{file.path}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "repo-main",
                if selected.read().is_some() || !query.is_empty() || remaining() {
                    div { class:"review-status",
                        if matches.is_empty() && done==total && remaining() { "All files reviewed" }
                        else if matches.is_empty() { "No matching files" }
                        else if selected.read().is_some() { "Showing one file" }
                        else { "{matches.len()} of {total} files" }
                        button { r#type:"button", class:"gbtn sm", onclick:clear, "Show all files" }
                    }
                }
                for file in matches {
                    if selected.read().as_ref().is_none_or(|p| p==&file.path) {
                        {
                            let path = file.path.clone();
                            let link = blob_path(&repo, &revision, &path);
                            let is_open = !collapsed.read().contains(&path);
                            let is_viewed = viewed.read().contains(&path);
                            let copy = path.clone();
                            let toggle = path.clone();
                            let patch = file.patch.clone();
                            let adds = file.additions;
                            let dels = file.deletions;
                            let percent = (100.0 * adds as f64 / (adds + dels).max(1) as f64).round() as u32;
                            rsx! {
                                div { key: "{file.path}", class: if is_viewed { "diff-card diff-viewed" } else { "diff-card" },
                                    div { class: "diff-head",
                                        span { class: "inline-actions",
                                            button { r#type:"button", class:"blob-icon-btn", aria_expanded:is_open,
                                                title: if is_open { "Collapse file" } else { "Expand file" },
                                                onclick: move |_| {
                                                    if is_open {collapsed.write().insert(toggle.clone());}
                                                    else {collapsed.write().remove(&toggle);}
                                                },
                                                Icon { name: if is_open {"chevron-down".to_owned()} else {"chevron-right".to_owned()}, size:13 }
                                            }
                                            if matches!(file.status.as_str(), "deleted" | "removed" | "D") || file.patch.contains("+++ /dev/null") {
                                                span { "{file.path}" }
                                            } else {
                                                a { href:link, title:"Open full file", "{file.path}" }
                                            }
                                            button { r#type:"button", class:"blob-icon-btn", title:"Copy path",
                                                onclick: move |_| copy_with_feedback(&copy,on_flash,"Path copied"),
                                                Icon { name:"copy".to_owned(),size:13 }
                                            }
                                        }
                                        span { class:"inline-actions",
                                            if !file.patch.is_empty() {
                                                button { r#type:"button", class:"gbtn sm ghost", title:"Copy file diff",
                                                    onclick: move |_| copy_with_feedback(&patch,on_flash,"Diff copied"), "Copy diff" }
                                            }
                                            label { class:"diff-viewed-chk",
                                                input { r#type:"checkbox", checked:is_viewed,
                                                    onchange: move |e| {
                                                        if e.checked() {
                                                            viewed.write().insert(path.clone());
                                                            collapsed.write().insert(path.clone());
                                                            if remaining() { selected.set(None); }
                                                        } else {
                                                            viewed.write().remove(&path);
                                                            collapsed.write().remove(&path);
                                                        }
                                                    }
                                                }
                                                "Viewed"
                                            }
                                            span { span {class:"diff-stat-add", "+{adds}"} " " span {class:"diff-stat-del", "-{dels}"} }
                                            span { class:"diffstat-bar",
                                                i {class:"add",style:"width:{percent}%"}
                                                i {class:"del",style:"width:{100-percent}%"}
                                            }
                                        }
                                    }
                                    if is_open {
                                        if file.patch.is_empty() { div {class:"gbox-body mute", "No text diff available."} }
                                        else { {render_diff_table(&file.patch, Some(&file.path), split())} }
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

use crate::protocol::SymbolItem;
use crate::source::{Lines, anchor, fenced, matching_lines, ordered, parse_lines, snippet};
use dioxus::prelude::*;
use halo_plugin::kit::{Icon, copy_with_feedback};
use halo_protocol::Flash;

pub(super) fn initial_range(path: &str, count: usize) -> Option<Lines> {
    let location = web_sys::window()?.location();
    if location.pathname().ok()? != path {
        return None;
    }
    parse_lines(&location.hash().ok()?, count)
}

pub(super) fn copy_link(path: &str, lines: Option<Lines>, on_flash: EventHandler<Flash>) {
    if let Some(origin) = web_sys::window().and_then(|w| w.location().origin().ok()) {
        let link = format!("{origin}{path}{}", anchor(lines));
        copy_with_feedback(&link, on_flash, "Link copied");
    }
}

pub(super) fn sync_fragment(lines: Option<Lines>) {
    if let Some(window) = web_sys::window()
        && let Ok(history) = window.history()
        && let Ok(state) = history.state()
        && let Ok(href) = window.location().href()
    {
        let base = href.split('#').next().unwrap_or_default();
        let url = format!("{base}{}", anchor(lines));
        if href != url {
            let _ = history.replace_state_with_url(&state, "", Some(&url));
        }
    }
}

pub(super) fn reveal(line: usize) {
    if let Some(cell) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|doc| {
            doc.query_selector(&format!(".code-table #L{line} .ln"))
                .ok()
                .flatten()
        })
    {
        let options = web_sys::ScrollIntoViewOptions::new();
        options.set_block(web_sys::ScrollLogicalPosition::Center);
        options.set_inline(web_sys::ScrollLogicalPosition::Nearest);
        cell.scroll_into_view_with_scroll_into_view_options(&options);
    }
}

fn jump(mut selection: Signal<Option<Lines>>, range: Lines) {
    selection.set(Some(range));
    reveal(ordered(range).0);
}

#[component]
pub(super) fn SourceTools(
    text: ReadSignal<String>,
    lang: String,
    link: String,
    mut selection: Signal<Option<Lines>>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut query = use_signal(String::new);
    let mut exact = use_signal(|| false);
    let mut wrap = use_signal(|| false);
    let mut focus = use_signal(|| false);
    let mut tabs = use_signal(|| 4);
    let results = use_memo(move || matching_lines(&text.read(), &query.read(), exact()));
    let count = results.read().len();
    let current = selection().and_then(|range| results.read().iter().position(|v| *v == range));
    let go = move |back: bool| {
        if count == 0 {
            return;
        }
        let idx = match (current, back) {
            (Some(i), true) => (i + count - 1) % count,
            (Some(i), false) => (i + 1) % count,
            (None, true) => count - 1,
            (None, false) => 0,
        };
        jump(selection, results.read()[idx]);
    };
    rsx! {
        div { class: "source-tools", "data-tabs": "{tabs}", "data-wrap": "{wrap}", "data-focus": "{focus}",
            div { class: "source-controls",
                div { class: "source-find",
                    Icon { name: "search".to_owned(), size: 14 }
                    input {
                        r#type: "search", placeholder: "Find or :line",
                        aria_label: "Find in file or jump to :line",
                        title: "Enter for next, Shift+Enter for previous, :42 or :42-60 for lines",
                        spellcheck: "false", autocomplete: "off", value: "{query}",
                        oninput: move |e| query.set(e.value()),
                        onkeydown: move |e| match e.key() {
                            Key::Enter => {e.prevent_default();go(e.modifiers().shift());},
                            Key::Escape => query.set(String::new()),
                            _ => {}
                        }
                    }
                    if !query.read().is_empty() {
                        span { class: "source-count", role: "status",
                            if let Some(i) = current { "{i+1}/{count}" }
                            else if count == 0 { "No results" }
                            else if count == 1 { "1 result" }
                            else { "{count} lines" }
                        }
                    }
                }
                if !query.read().is_empty() {
                    div { class: "blob-btn-group", role: "group", aria_label: "Find in file",
                        button { r#type: "button", title: "Match case", aria_pressed: exact(),
                            class: if exact() {"on"} else {""}, onclick: move |_| exact.toggle(), "Aa" }
                        button { r#type: "button", title: "Previous result (Shift+Enter)", disabled: count==0,
                            onclick: move |_| go(true), "↑" }
                        button { r#type: "button", title: "Next result (Enter)", disabled: count==0,
                            onclick: move |_| go(false), "↓" }
                    }
                }
                div { class: "blob-btn-group source-options", role: "group", aria_label: "Source display",
                    button { r#type: "button", class: if wrap() {"on"} else {""},
                        title: "Wrap long lines (W)", aria_pressed: wrap(), "data-reader": "w",
                        onclick: move |_| wrap.toggle(), "Wrap" }
                    button { r#type: "button", title: "Change tab width", onclick: move |_| tabs.set(if tabs()==8 {2} else {tabs()*2}), "Tab {tabs}" }
                    button { r#type: "button", class: if focus() {"on"} else {""},
                        title: "Toggle distraction-free reading (Z)", aria_pressed: focus(), "data-reader": "z",
                        onclick: move |_| focus.toggle(), if focus() { "Exit focus" } else { "Focus" } }
                }
            }
            if let Some(range) = selection() {
                div { class: "source-selection",
                    span { class: "source-range", "{anchor(Some(range)).trim_start_matches('#')}" }
                    button { r#type: "button", class: "gbtn sm ghost", onclick: move |_| {
                        copy_with_feedback(&snippet(&text.read(),range),on_flash,"Source copied");
                    }, "Copy" }
                    button { r#type: "button", class: "gbtn sm ghost", title: "Copy as fenced Markdown",
                        onclick: move |_| {
                            copy_with_feedback(&fenced(&snippet(&text.read(),range), &lang),on_flash,"Markdown copied");
                        }, "Markdown" }
                    button { r#type: "button", class: "gbtn sm ghost", title: "Copy link to selection (Y)",
                        onclick: move |_| copy_link(&link, Some(range),on_flash), "Link" }
                    button { r#type: "button", class: "blob-icon-btn", title: "Clear selection", onclick: move |_| selection.set(None), "×" }
                }
            }
        }
    }
}

#[component]
pub(super) fn SymbolOutline(
    symbols: Vec<SymbolItem>,
    selection: Signal<Option<Lines>>,
    count: usize,
) -> Element {
    let mut query = use_signal(String::new);
    let filter = query.read().trim().to_lowercase();
    let matches: Vec<_> = symbols
        .iter()
        .filter(|s| {
            (1..=count).contains(&s.line)
                && (s.name.to_lowercase().contains(&filter)
                    || s.kind.to_lowercase().contains(&filter))
        })
        .collect();
    let current = selection().map(ordered).map(|p| p.0);
    rsx! {
        aside { class: "symbol-outline", aria_label: "Symbol outline",
            div { class: "symbol-outline-head", "Symbols ({matches.len()})" }
            input { r#type: "search", class: "symbol-filter", placeholder: "Filter symbols…",
                aria_label: "Filter symbols", value: "{query}", oninput: move |e| query.set(e.value()) }
            if matches.is_empty() { div { class: "tree-empty", "No matching symbols" } }
            ul { class: "symbol-outline-list",
                for sym in matches {
                    {
                        let ln = sym.line;
                        let end = sym.end_line.min(count);
                        let active = current == Some(ln);
                        rsx! {
                            li {
                                a { href: "#L{ln}", class: if active { "symbol-item on" } else { "symbol-item" },
                                    title: "{sym.name}", onclick: move |e| {e.prevent_default();jump(selection,(ln,ln));},
                                    span { class: "sym-kind sym-kind-{sym.kind}", "{sym.kind}" }
                                    span { class: "sym-name", "{sym.name}" }
                                    span { class: "sym-line", "L{ln}" }
                                }
                                if end>ln {
                                    button { r#type: "button", class: "blob-icon-btn", title: "Select {sym.name} (lines {ln}–{end})",
                                        onclick: move |_| jump(selection,(ln,end)), "↔" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

//! Shared Dioxus UI kit primitives driven by `halo-protocol::tokens` and `halo-core`.

use crate::web::BrowserTransport;
use dioxus::prelude::*;
use halo_core::{
    DensityMode, HaloTransportExt, NavLayout, PaletteItem, PaletteKind, PaletteMode, PaletteState,
    StylePreset, ThemeMode, UiPrefs,
    format::{bar_state, format_relative_time},
};
use halo_protocol::{
    CreateSshKeyReq, Flash, FlashKind, SessionInfo, SshKeyItem, StatusTone,
    tokens::{BRESILLA_LOGO_SVG, icon_path},
};

/// Context holding dynamic plugin-contributed command palette items.
#[derive(Clone, Copy)]
pub struct DynamicPaletteCtx(pub Signal<Vec<PaletteItem>>);

/// Keyboard shortcut description rendered inside `ShortcutsModal`.
#[derive(Clone, PartialEq, Eq)]
pub struct ShortcutHint {
    pub keys: String,
    pub label: String,
}

/// Context holding active plugin keyboard shortcut hints.
#[derive(Clone, Copy)]
pub struct PluginShortcutsCtx(pub Signal<Vec<ShortcutHint>>);

/// Shared appearance preferences for the header and Info settings.
#[derive(Clone, Copy)]
pub struct UiPrefsCtx {
    pub prefs: Signal<UiPrefs>,
    pub on_change: Callback<UiPrefs>,
}

/// Replaces the dynamic command palette items contributed by the active plugin.
pub fn set_palette_items(items: Vec<PaletteItem>) {
    if let Some(mut ctx) = try_consume_context::<DynamicPaletteCtx>() {
        let changed = *ctx.0.peek() != items;
        if changed {
            ctx.0.set(items);
        }
    }
}

/// Replaces the plugin-specific keyboard shortcuts shown in the `?` shortcuts modal.
pub fn set_plugin_shortcuts(items: Vec<ShortcutHint>) {
    if let Some(mut ctx) = try_consume_context::<PluginShortcutsCtx>() {
        let changed = *ctx.0.peek() != items;
        if changed {
            ctx.0.set(items);
        }
    }
}

/// Async sleep in milliseconds without `eval`, safe under strict CSP.
pub async fn sleep_ms(ms: u32) {
    gloo_timers::future::TimeoutFuture::new(ms).await;
}

/// Attaches a CSP-safe global `keydown` listener ignoring modifier chords and editable inputs.
/// Returns `true` from the callback to call `preventDefault()`.
pub fn bind_window_keydown<F: FnMut(&str) -> bool + 'static>(mut on_key: F) {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(win) = web_sys::window() else {
        return;
    };
    let cb =
        Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
            if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
                return;
            }
            if let Some(target) = ev.target()
                && let Ok(el) = target.dyn_into::<web_sys::Element>()
            {
                if el
                    .closest("input,textarea,select,[contenteditable='true']")
                    .ok()
                    .flatten()
                    .is_some()
                {
                    return;
                }
                if el
                    .get_attribute("contenteditable")
                    .is_some_and(|v| v.is_empty() || v == "true")
                {
                    return;
                }
            }
            let key = ev.key();
            if on_key(&key) {
                ev.prevent_default();
            }
        });
    let _ = win.add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
    cb.forget();
}

/// Owned `EventSource` wrapper that closes the stream cleanly on drop (CSP-safe, no `eval`).
pub struct SseHandle {
    es: web_sys::EventSource,
    _msg_cbs: Vec<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::MessageEvent)>>,
    _open_cb: wasm_bindgen::closure::Closure<dyn FnMut()>,
    _err_cb: wasm_bindgen::closure::Closure<dyn FnMut()>,
}

impl Drop for SseHandle {
    fn drop(&mut self) {
        self.es.close();
    }
}

/// Opens a same-origin `EventSource` and forwards named SSE events into Rust callbacks.
pub fn open_sse<FOpen, FErr, FMsg>(
    url: &str,
    event_names: &[&str],
    on_open: FOpen,
    on_error: FErr,
    on_event: FMsg,
) -> Option<SseHandle>
where
    FOpen: FnMut() + 'static,
    FErr: FnMut() + 'static,
    FMsg: FnMut(String, String, String) + 'static,
{
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::{JsCast, closure::Closure};

    let es = web_sys::EventSource::new(url).ok()?;
    let open_cb = Closure::<dyn FnMut()>::new(on_open);
    es.set_onopen(Some(open_cb.as_ref().unchecked_ref()));
    let err_cb = Closure::<dyn FnMut()>::new(on_error);
    es.set_onerror(Some(err_cb.as_ref().unchecked_ref()));

    let handler = Rc::new(RefCell::new(on_event));
    let mut msg_cbs = Vec::with_capacity(event_names.len() + 1);

    {
        let h = Rc::clone(&handler);
        let cb =
            Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |ev: web_sys::MessageEvent| {
                let data = ev.data().as_string().unwrap_or_default();
                let id = ev.last_event_id();
                (h.borrow_mut())("message".to_owned(), id, data);
            });
        es.set_onmessage(Some(cb.as_ref().unchecked_ref()));
        msg_cbs.push(cb);
    }

    for &name in event_names {
        let ev_name = name.to_owned();
        let h = Rc::clone(&handler);
        let cb =
            Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |ev: web_sys::MessageEvent| {
                let data = ev.data().as_string().unwrap_or_default();
                let id = ev.last_event_id();
                (h.borrow_mut())(ev_name.clone(), id, data);
            });
        let _ = es.add_event_listener_with_callback(name, cb.as_ref().unchecked_ref());
        msg_cbs.push(cb);
    }

    Some(SseHandle {
        es,
        _msg_cbs: msg_cbs,
        _open_cb: open_cb,
        _err_cb: err_cb,
    })
}

/// Toast entry managed by `ToastStack`.
#[derive(Clone, PartialEq)]
pub struct ToastItem {
    pub id: u64,
    pub flash: Flash,
}

impl ToastItem {
    pub fn timeout_ms(&self) -> Option<i32> {
        match self.flash.kind {
            FlashKind::Info | FlashKind::Success => Some(4500),
            FlashKind::Warn | FlashKind::Error => None,
        }
    }
}

fn write_clipboard(text: &str) -> impl Future<Output = bool> + use<> {
    let write = web_sys::window()
        .map(|w| w.navigator().clipboard())
        .filter(|clip| !clip.is_undefined())
        .map(|clip| clip.write_text(text));
    async move {
        match write {
            Some(promise) => promise.await.is_ok(),
            None => false,
        }
    }
}

pub fn copy_to_clipboard(text: &str) {
    let write = write_clipboard(text);
    spawn(async move {
        write.await;
    });
}

pub fn copy_with_feedback(text: &str, on_flash: EventHandler<Flash>, message: &'static str) {
    let write = write_clipboard(text);
    spawn(async move {
        on_flash.call(if write.await {
            Flash::success(message)
        } else {
            Flash::error("Copy failed. Check clipboard access in your browser.")
        });
    });
}

/// Scrolls the highlighted result into the nearest visible part of its list.
pub fn reveal_result(selector: &str) {
    if let Some(item) = web_sys::window()
        .and_then(|win| win.document())
        .and_then(|doc| doc.query_selector(selector).ok().flatten())
    {
        let options = web_sys::ScrollIntoViewOptions::new();
        options.set_block(web_sys::ScrollLogicalPosition::Nearest);
        item.scroll_into_view_with_scroll_into_view_options(&options);
    }
}

/// Reveals the current tab without moving the document.
pub fn reveal_active_tab(selector: &str) {
    use wasm_bindgen::JsCast;
    let Some(tab) = web_sys::window()
        .and_then(|win| win.document())
        .and_then(|doc| doc.query_selector(selector).ok().flatten())
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let Some(strip) = tab.parent_element() else {
        return;
    };
    let width = strip.client_width();
    if width > 0 && strip.scroll_width() > width {
        let start = tab.offset_left();
        let end = start + tab.offset_width();
        if start < strip.scroll_left() || end > strip.scroll_left() + width {
            strip.set_scroll_left((start + end - width) / 2);
        }
    }
}

/// Scrolls the viewport to an element ID, or to the top if omitted or absent.
pub fn scroll_to_element_or_top(id: Option<&str>) {
    let Some(win) = web_sys::window() else {
        return;
    };
    if let Some(a) = id.filter(|s| !s.is_empty())
        && let Some(doc) = win.document()
        && let Some(el) = doc.get_element_by_id(a)
    {
        el.scroll_into_view();
        return;
    }
    win.scroll_to_with_x_and_y(0.0, 0.0);
}

/// Reads a query parameter from the current browser URL.
pub fn query_value(key: &str) -> Option<String> {
    let href = web_sys::window()?.location().href().ok()?;
    web_sys::Url::new(&href).ok()?.search_params().get(key)
}

/// Updates a view selection in place, clearing the previous view's fragment.
pub fn replace_view_query(key: &str, value: Option<&str>) {
    if let Some(window) = web_sys::window()
        && let Ok(href) = window.location().href()
        && let Ok(url) = web_sys::Url::new(&href)
        && let Ok(history) = window.history()
    {
        if let Some(value) = value {
            url.search_params().set(key, value);
        } else {
            url.search_params().delete(key);
        }
        url.set_hash("");
        let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url.href()));
    }
}

/// Initializes heading links and restores the fragment after async rendering.
pub fn document_mounted() {
    if let Some(window) = web_sys::window()
        && let Ok(event) = web_sys::Event::new("halo-document")
    {
        let _ = window.dispatch_event(&event);
    }
}

/// Returns the current browser pathname (always starting with `/`).
pub fn current_url_path() -> String {
    web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "/".to_owned())
}

/// Pushes a new browser history entry if the pathname differs from the current one.
pub fn push_url_path(path: &str) {
    let target = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    if current_url_path() == target {
        return;
    }
    if let Some(hist) = web_sys::window().and_then(|w| w.history().ok()) {
        let _ = hist.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&target));
    }
}

/// Replaces the current browser history entry without creating a new back-stack step.
pub fn replace_url_path(path: &str) {
    let target = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    if let Some(hist) = web_sys::window().and_then(|w| w.history().ok()) {
        let _ = hist.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&target));
    }
}

/// Listens for browser Back/Forward (`popstate`) events and invokes `on_pop` with the new pathname.
pub fn bind_window_popstate<F: FnMut(String) + 'static>(mut on_pop: F) {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(win) = web_sys::window() else {
        return;
    };
    let cb = Closure::<dyn FnMut()>::new(move || {
        on_pop(current_url_path());
    });
    let _ = win.add_event_listener_with_callback("popstate", cb.as_ref().unchecked_ref());
    cb.forget();
}

/// Registers a document-level click listener for in-app book/blob anchor navigation.
pub fn bind_book_link_clicks<F: FnMut(&str, &str, &str) + 'static>(mut on_hit: F) {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
        let Some(target) = ev.target() else {
            return;
        };
        let Ok(el) = target.dyn_into::<web_sys::Element>() else {
            return;
        };
        if let Ok(Some(anchor)) = el.closest(".repo-book-article a[data-book-slug]") {
            if let Some(slug) = anchor.get_attribute("data-book-slug")
                && !slug.is_empty()
            {
                ev.prevent_default();
                let frag = anchor.get_attribute("data-book-anchor").unwrap_or_default();
                on_hit("book", &slug, &frag);
            }
        } else if let Ok(Some(anchor)) = el.closest(".repo-book-article a[data-repo-blob]")
            && let Some(path) = anchor.get_attribute("data-repo-blob")
            && !path.is_empty()
        {
            ev.prevent_default();
            on_hit("blob", &path, "");
        }
    });
    let _ = doc.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
    cb.forget();
}

#[component]
pub fn Icon(
    name: String,
    #[props(default = 16)] size: u16,
    #[props(default)] class: String,
) -> Element {
    let inner = icon_path(&name);
    rsx! {
        svg {
            class: "{class}",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "2",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            dangerous_inner_html: "{inner}"
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct BandTab {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub count: Option<String>,
    pub tone: StatusTone,
    pub active: bool,
}

impl BandTab {
    pub fn sections(active: &str, items: &[(&str, &str, &str)]) -> Vec<Self> {
        items
            .iter()
            .map(|&(id, label, icon)| Self {
                id: id.into(),
                label: label.into(),
                icon: icon.into(),
                count: None,
                tone: StatusTone::None,
                active: active == id,
            })
            .collect()
    }
}

#[component]
pub fn PageBand(
    title: String,
    icon: String,
    #[props(default)] crumbs: Vec<(String, String)>,
    #[props(default)] small: Option<String>,
    #[props(default)] summary: Option<Element>,
    #[props(default)] tabs: Vec<BandTab>,
    #[props(default)] on_crumb: EventHandler<String>,
    #[props(default)] on_tab: EventHandler<String>,
) -> Element {
    let current = tabs.iter().position(|tab| tab.active);
    use_effect(use_reactive((&current,), |(index,)| {
        if index.is_some() {
            reveal_active_tab(".band .tabs > .on");
        }
    }));
    rsx! {
        div { class: "band",
            div { class: "head",
                div { class: "title",
                    if !icon.is_empty() {
                        Icon { name: icon, size: 20 }
                    }
                    for (target, label) in crumbs {
                        {
                            let tgt = target.clone();
                            rsx! {
                                a {
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        on_crumb.call(tgt.clone());
                                    },
                                    "{label}"
                                }
                                span { class: "sep", aria_hidden: "true", "/" }
                            }
                        }
                    }
                    strong { "{title}" }
                    if let Some(sm) = small {
                        small { "{sm}" }
                    }
                }
                div { class: "summary",
                    if let Some(s) = summary {
                        {s}
                    }
                }
            }
            if !tabs.is_empty() {
                nav { class: "tabs", aria_label: "Page tabs",
                    for t in tabs {
                        {
                            let tid = t.id.clone();
                            let cls = if t.active { "on" } else { "" };
                            let count_cls = format!("count {}", t.tone.css_class());
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "{cls}",
                                    aria_current: if t.active { "page" },
                                    onclick: move |_| on_tab.call(tid.clone()),
                                    if !t.icon.is_empty() {
                                        Icon { name: t.icon, size: 16 }
                                    }
                                    span { class: "label", "{t.label}" }
                                    if let Some(cnt) = t.count {
                                        span { class: "{count_cls}", "{cnt}" }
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

/// Returns current Unix epoch seconds from the browser clock, falling back to `<meta name="halo-now">`.
pub fn page_now_secs() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        let ms = js_sys::Date::now();
        if ms.is_finite() && ms > 0.0 {
            return (ms / 1000.0) as i64;
        }
    }
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector("meta[name='halo-now']").ok().flatten())
        .and_then(|el| el.get_attribute("content"))
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
}

#[component]
pub fn CopyButton(text: String, #[props(default = "Copy".to_owned())] title: String) -> Element {
    let mut result = use_signal(|| None::<bool>);
    let mut latest = use_signal(|| 0u64);
    let (cls, icon, label) = match result() {
        Some(true) => ("iconbtn done", "check", "Copied"),
        Some(false) => ("iconbtn failed", "x", "Copy failed"),
        None => ("iconbtn", "copy", title.as_str()),
    };
    rsx! {
        button {
            r#type: "button",
            class: "{cls}",
            title: "{label}",
            aria_label: "{label}",
            aria_live: "polite",
            onclick: move |_| {
                let attempt = *latest.peek() + 1;
                latest.set(attempt);
                let write = write_clipboard(&text);
                spawn(async move {
                    let copied = write.await;
                    if *latest.peek() != attempt {
                        return;
                    }
                    result.set(Some(copied));
                    sleep_ms(1400).await;
                    if *latest.peek() == attempt {
                        result.set(None);
                    }
                });
            },
            Icon { name: icon.to_owned(), size: 15 }
        }
    }
}

#[component]
pub fn StatusDot(tone: StatusTone) -> Element {
    let cls = format!("st {}", tone.css_class());
    rsx! { span { class: "{cls}" } }
}

#[derive(Props, Clone, PartialEq)]
pub struct BadgeProps {
    pub label: String,
    #[props(default = StatusTone::None)]
    pub tone: StatusTone,
}

#[component]
pub fn Badge(props: BadgeProps) -> Element {
    let cls = format!("pill {}", props.tone.css_class());
    rsx! { span { class: "{cls}", "{props.label}" } }
}

#[component]
pub fn UsageBar(ratio: f64) -> Element {
    let (pct, tone) = bar_state(ratio);
    let cls = tone.css_class();
    rsx! {
        span { class: "bar",
            i { class: "{cls}", style: "width: {pct}%;" }
        }
        "{pct}%"
    }
}

#[component]
pub fn ToastStack(toasts: Vec<ToastItem>, on_dismiss: EventHandler<u64>) -> Element {
    if toasts.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "toast-stack", role: "region", aria_live: "polite", aria_label: "Notifications",
            for t in toasts {
                {
                    let id = t.id;
                    let (cls, icon) = match t.flash.kind {
                        FlashKind::Success => ("toast ok", "check"),
                        FlashKind::Warn => ("toast warn", "warning"),
                        FlashKind::Error => ("toast fail", "x"),
                        FlashKind::Info => ("toast", "info"),
                    };
                    rsx! {
                        div { key: "{id}", class: "{cls}",
                            Icon { name: icon.to_owned(), class: "toast-icon".to_owned() }
                            span { "{t.flash.message}" }
                            if let Some(ms) = t.timeout_ms() {
                                i { class: "toast-clock", aria_hidden: "true", style: "animation-duration: {ms}ms" }
                            }
                            button {
                                r#type: "button",
                                class: "toast-x",
                                aria_label: "Dismiss",
                                onclick: move |_| on_dismiss.call(id),
                                Icon { name: "x".to_owned(), size: 14 }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct SparkPoint {
    pub label: String,
    pub value: f64,
    pub display: String,
}

#[component]
pub fn Sparkline(
    points: Vec<SparkPoint>,
    #[props(default = 120)] width: u32,
    #[props(default = 28)] height: u32,
) -> Element {
    let mut hovered = use_signal(|| Option::<usize>::None);
    if points.len() < 2 {
        return rsx! { span { class: "mute", "—" } };
    }
    let min_v = points.iter().map(|p| p.value).fold(f64::INFINITY, f64::min);
    let max_v = points
        .iter()
        .map(|p| p.value)
        .fold(f64::NEG_INFINITY, f64::max);
    let span = (max_v - min_v).max(1e-9);
    let w = width as f64;
    let h = height as f64;
    let pad = 2.0;
    let coords: Vec<(f64, f64)> = points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let x = pad + (i as f64 / (points.len() - 1) as f64) * (w - 2.0 * pad);
            let y = (h - pad) - ((p.value - min_v) / span) * (h - 2.0 * pad);
            (x, y)
        })
        .collect();
    let poly: String = coords
        .iter()
        .map(|(x, y)| format!("{x:.1},{y:.1}"))
        .collect::<Vec<_>>()
        .join(" ");
    let area = format!(
        "{:.1},{:.1} {} {:.1},{:.1}",
        coords[0].0,
        h - pad,
        poly,
        coords[coords.len() - 1].0,
        h - pad
    );
    let n = points.len();
    let active_idx = hovered().filter(|&i| i < n);
    let active_pt = active_idx.map(|i| (&points[i], coords[i]));

    rsx! {
        span {
            class: "spark-wrap",
            onmouseleave: move |_| hovered.set(None),
            svg {
                class: "spark",
                width: "{width}",
                height: "{height}",
                view_box: "0 0 {width} {height}",
                polygon {
                    points: "{area}",
                    fill: "color-mix(in srgb, var(--accent) 16%, transparent)",
                }
                polyline { points: "{poly}" }
                if let Some((_, (cx, cy))) = active_pt {
                    line {
                        x1: "{cx:.1}",
                        y1: "0",
                        x2: "{cx:.1}",
                        y2: "{height}",
                        stroke: "var(--line-strong)",
                        stroke_width: "1",
                    }
                    circle {
                        cx: "{cx:.1}",
                        cy: "{cy:.1}",
                        r: "2.5",
                        fill: "var(--accent)",
                    }
                }
                for (idx, (cx, _)) in coords.iter().enumerate() {
                    {
                        let seg_w = (w / n as f64).max(3.0);
                        let rx = (cx - seg_w / 2.0).max(0.0);
                        rsx! {
                            rect {
                                x: "{rx:.1}",
                                y: "0",
                                width: "{seg_w:.1}",
                                height: "{height}",
                                fill: "transparent",
                                onmouseenter: move |_| hovered.set(Some(idx)),
                            }
                        }
                    }
                }
            }
            if let Some((pt, _)) = active_pt {
                span { class: "spark-tip", "{pt.label}: {pt.display}" }
            }
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct BarSegment {
    pub label: String,
    pub value: f64,
    pub display: String,
    pub color: String,
}

#[component]
pub fn SegmentedBar(
    segments: Vec<BarSegment>,
    #[props(default = true)] show_legend: bool,
) -> Element {
    let total: f64 = segments.iter().map(|s| s.value.max(0.0)).sum();
    if total <= 0.0 || segments.is_empty() {
        return rsx! {};
    }
    rsx! {
        div {
            div { class: "seg-bar",
                for seg in &segments {
                    if seg.value > 0.0 {
                        {
                            let pct = (seg.value / total) * 100.0;
                            let tip = format!("{}: {} ({pct:.1}%)", seg.label, seg.display);
                            rsx! {
                                i {
                                    title: "{tip}",
                                    style: "width: {pct:.2}%; background: {seg.color};",
                                }
                            }
                        }
                    }
                }
            }
            if show_legend {
                div { class: "seg-legend",
                    for seg in &segments {
                        if seg.value > 0.0 {
                            span { class: "seg-item",
                                span { class: "seg-dot", style: "background: {seg.color};" }
                                span { "{seg.label}" }
                                strong { "{seg.display}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn SortTh(
    label: String,
    column: String,
    active_col: String,
    descending: bool,
    #[props(default = false)] numeric: bool,
    on_sort: EventHandler<String>,
) -> Element {
    let is_active = active_col == column;
    let aria_sort = if !is_active {
        "none"
    } else if descending {
        "descending"
    } else {
        "ascending"
    };
    let cls = if numeric { "num" } else { "" };
    let col = column.clone();
    rsx! {
        th { class: "{cls}", aria_sort: "{aria_sort}",
            button {
                r#type: "button",
                class: "sort-th",
                onclick: move |_| on_sort.call(col.clone()),
                span { "{label}" }
                if is_active {
                    span { class: "sort-ind", if descending { "▼" } else { "▲" } }
                }
            }
        }
    }
}

#[component]
pub fn RelativeTime(ts: Option<i64>, #[props(default)] title: String) -> Element {
    let now = page_now_secs();
    let rel = format_relative_time(ts, now);
    let tip = if !title.is_empty() {
        title
    } else {
        ts.map(|v| v.to_string()).unwrap_or_default()
    };
    rsx! {
        time { title: "{tip}", "{rel}" }
    }
}

#[component]
pub fn TreeToggle(
    mut expanded: Signal<bool>,
    label: String,
    #[props(default)] current: String,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "btn tree-toggle",
            aria_expanded: expanded(),
            onclick: move |_| expanded.toggle(),
            Icon { name: "sidebar".to_owned(), size: 15 }
            "{label}"
            if !current.is_empty() {
                span { title: "{current}", "{current}" }
            }
            Icon { name: "chevron-down".to_owned(), size: 14 }
        }
    }
}

#[component]
pub fn FilterField(placeholder: String, value: String, on_filter: EventHandler<String>) -> Element {
    rsx! {
        label { class: "filter-field",
            Icon { name: "search".to_owned(), size: 15 }
            input {
                r#type: "search",
                placeholder: "{placeholder}",
                aria_label: "{placeholder}",
                value: "{value}",
                oninput: move |e| on_filter.call(e.value()),
            }
        }
    }
}

#[component]
pub fn EmptyState(icon: String, title: String, #[props(default)] hint: String) -> Element {
    rsx! {
        div { class: "empty-state",
            Icon { name: icon, size: 28 }
            b { "{title}" }
            if !hint.is_empty() {
                span { "{hint}" }
            }
        }
    }
}

#[component]
pub fn SkeletonTiles(#[props(default = 4)] count: usize) -> Element {
    rsx! {
        div { class: "grid", aria_busy: "true",
            for i in 0..count {
                div { key: "{i}", class: "skel skel-tile" }
            }
        }
    }
}

#[component]
pub fn SkeletonRows(#[props(default = 5)] count: usize) -> Element {
    rsx! {
        div { class: "card", aria_busy: "true",
            for i in 0..count {
                div { key: "{i}", class: "skel skel-line" }
            }
        }
    }
}

#[component]
pub fn LiveStatusPill(
    label: String,
    #[props(default = true)] active: bool,
    #[props(default = StatusTone::Ok)] tone: StatusTone,
    on_toggle: EventHandler<()>,
    on_refresh: EventHandler<()>,
) -> Element {
    let cls = if active {
        "live-pill active"
    } else {
        "live-pill"
    };
    rsx! {
        span { class: "{cls}",
            StatusDot { tone: if active { tone } else { StatusTone::None } }
            span { "{label}" }
            button {
                r#type: "button",
                title: if active { "Pause auto-refresh" } else { "Resume auto-refresh" },
                aria_label: if active { "Pause auto-refresh" } else { "Resume auto-refresh" },
                onclick: move |_| on_toggle.call(()),
                if active { "Pause" } else { "Resume" }
            }
            button {
                r#type: "button",
                title: "Refresh now",
                aria_label: "Refresh now",
                onclick: move |_| on_refresh.call(()),
                Icon { name: "refresh".to_owned(), size: 14 }
            }
        }
    }
}

#[component]
pub fn ModalLayer(
    label: String,
    #[props(default = "modal-backdrop".to_owned())] class: String,
    on_close: EventHandler<()>,
    children: Element,
) -> Element {
    use wasm_bindgen::JsCast;
    let layer =
        use_hook(|| std::rc::Rc::new(std::cell::OnceCell::<web_sys::HtmlDialogElement>::new()));
    let mounted = layer.clone();
    use_drop(move || {
        if let Some(dialog) = layer.get() {
            dialog.close();
        }
    });
    rsx! {
        dialog {
            class: "{class}",
            aria_label: "{label}",
            aria_modal: "true",
            onmounted: move |event| {
                if let Some(dialog) = event.data.downcast::<web_sys::Element>()
                    .and_then(|el| el.dyn_ref::<web_sys::HtmlDialogElement>()) {
                    let _ = mounted.set(dialog.clone());
                    let _ = dialog.show_modal();
                }
            },
            oncancel: move |_| on_close.call(()),
            onclick: move |_| on_close.call(()),
            {children}
        }
    }
}

#[component]
pub fn ConfirmDialog(
    open: bool,
    title: String,
    message: String,
    #[props(default)] confirm_phrase: Option<String>,
    #[props(default = "Confirm".to_owned())] confirm_label: String,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    let mut typed = use_signal(String::new);
    if !open {
        return rsx! {};
    }
    let ready = confirm_phrase
        .as_ref()
        .is_none_or(|p| typed().trim() == p.trim());
    rsx! {
        ModalLayer {
            label: title.clone(),
            on_close: move |_| {
                typed.set(String::new());
                on_cancel.call(());
            },
            div {
                class: "modal-card",
                onclick: move |e| e.stop_propagation(),
                h3 { style: "margin: 0 0 8px;", "{title}" }
                p { class: "mute", "{message}" }
                if let Some(phrase) = &confirm_phrase {
                    div { class: "fields", style: "margin: 12px 0;",
                        label { "Type {phrase}" }
                        input {
                            value: "{typed}",
                            placeholder: "{phrase}",
                            aria_label: "Type {phrase}",
                            autofocus: true,
                            oninput: move |e| typed.set(e.value()),
                        }
                    }
                }
                div { class: "actions", style: "justify-content: flex-end; margin-top: 12px;",
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| {
                            typed.set(String::new());
                            on_cancel.call(());
                        },
                        "Cancel"
                    }
                    button {
                        r#type: "button",
                        class: "danger small",
                        disabled: !ready,
                        onclick: move |_| {
                            typed.set(String::new());
                            on_confirm.call(());
                        },
                        "{confirm_label}"
                    }
                }
            }
        }
    }
}

#[component]
pub fn ShortcutsModal(
    open: bool,
    #[props(default)] plugin_shortcuts: Vec<ShortcutHint>,
    on_close: EventHandler<()>,
) -> Element {
    if !open {
        return rsx! {};
    }
    let globals = [
        (
            "Ctrl+K / /",
            "Open command palette & cross-service switcher",
        ),
        ("?", "Toggle keyboard shortcuts help"),
        ("Ctrl + / − / 0", "Zoom interface in, out, or reset to 100%"),
        ("Esc", "Close active modal, palette, or popover"),
    ];
    rsx! {
        ModalLayer {
            label: "Keyboard shortcuts",
            on_close: move |_| on_close.call(()),
            div {
                class: "modal-card",
                onclick: move |e| e.stop_propagation(),
                div { class: "top", style: "margin-bottom: 12px;",
                    strong { "Keyboard Shortcuts" }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| on_close.call(()),
                        "Esc"
                    }
                }
                div { class: "shortcut-grid",
                    for (k, desc) in globals {
                        kbd { "{k}" }
                        span { "{desc}" }
                    }
                }
                if !plugin_shortcuts.is_empty() {
                    hr { style: "border: 0; border-top: 1px solid var(--line); margin: 14px 0;" }
                    div { class: "mute", style: "font-size: var(--site-font-tiny); margin-bottom: 8px; text-transform: uppercase; letter-spacing: 0.06em;", "Current App" }
                    div { class: "shortcut-grid",
                        for sh in plugin_shortcuts {
                            kbd { "{sh.keys}" }
                            span { "{sh.label}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn FlashBanner(flash: Option<Flash>, on_dismiss: EventHandler<()>) -> Element {
    let Some(f) = flash else {
        return rsx! {};
    };
    let cls = match f.kind {
        FlashKind::Success => "flash ok",
        FlashKind::Warn => "flash warn",
        FlashKind::Error => "flash fail",
        FlashKind::Info => "flash",
    };
    rsx! {
        div { class: "{cls}",
            span { "{f.message}" }
            button { r#type: "button", class: "ghost small", onclick: move |_| on_dismiss.call(()), "Dismiss" }
        }
    }
}

#[component]
pub fn StatGrid(items: Vec<(String, String)>) -> Element {
    rsx! {
        div { class: "card",
            div { class: "stats",
                for (label, val) in items {
                    div {
                        span { class: "mute", "{label}" }
                        b { "{val}" }
                    }
                }
            }
        }
    }
}

#[component]
pub fn ConfirmButton(
    label: String,
    #[props(default = "danger small".to_owned())] class: String,
    on_confirm: EventHandler<()>,
) -> Element {
    let mut armed = use_signal(|| false);
    if armed() {
        rsx! {
            span { class: "row confirm-actions", role: "group", aria_label: "Confirm {label}",
                onkeydown: move |event| {
                    if event.key() == Key::Escape {
                        event.prevent_default();
                        event.stop_propagation();
                        armed.set(false);
                    }
                },
                button {
                    r#type: "button",
                    class: "danger small",
                    onclick: move |_| {
                        armed.set(false);
                        on_confirm.call(());
                    },
                    "Confirm {label}"
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onmounted: move |event| async move {
                        let _ = event.set_focus(true).await;
                    },
                    onclick: move |_| armed.set(false),
                    "Cancel"
                }
            }
        }
    } else {
        rsx! {
            button {
                r#type: "button",
                class: "{class}",
                onclick: move |_| armed.set(true),
                "{label}"
            }
        }
    }
}

fn nav_icon_for(tab_id: &str) -> &'static str {
    match tab_id {
        "hive" | "devices" | "cluster" => "server",
        "nest" => "disk",
        "dump" => "drive",
        "theme" => "palette",
        "buckets" => "box",
        "caches" => "database",
        "pins" => "pins",
        "repos" | "workspace" => "repo",
        "queues" => "builds",
        "builders" => "cpu",
        "overview" => "overview",
        "tunnels" => "broadcast",
        "edges" => "branch",
        "posture" => "shield",
        "topology" => "fork",
        "persons" | "profile" => "user",
        "orgs" => "org",
        "groups" => "users",
        "oauth2" => "shield",
        "ssh" | "keys" | "tokens" => "key",
        "artifacts" => "activity",
        "service_accounts" => "bot",
        "system" | "settings" => "settings",
        "issues" => "issue",
        "patches" => "pr",
        "explore" => "globe",
        "work" | "board" => "kanban",
        "plan" | "roadmap" => "milestone",
        "insights" | "dashboard" => "overview",
        "inbox" => "comment",
        _ => "folder",
    }
}

#[component]
fn AccountAppearance() -> Element {
    let Some(ctx) = try_consume_context::<UiPrefsCtx>() else {
        return rsx! {};
    };
    let current = ctx.prefs.read();
    let cur_style = current.style;
    let cur_theme = current.theme;
    let cur_density = current.density;
    let cur_nav = current.nav_layout;
    let cur_hue = current.accent_hue;
    let cur_locked = current.hue_locked;
    let cur_zoom = current.zoom_pct;
    drop(current);

    let swatches: &[(u16, &str)] = &[
        (210, "Blue"),
        (165, "Teal"),
        (265, "Violet"),
        (340, "Rose"),
        (28, "Amber"),
        (135, "Green"),
    ];

    rsx! {
        div { class: "account-appearance",
            div { class: "account-caption", "Skin" }
            div { class: "account-styles", role: "group", aria_label: "Skin",
                for style in [StylePreset::Pixel, StylePreset::Tsugumori, StylePreset::Material] {
                    button {
                        r#type: "button", class: "account-choice",
                        aria_pressed: cur_style == style,
                        onclick: move |_| {
                            let mut prefs = ctx.prefs.peek().clone();
                            prefs.style = style;
                            ctx.on_change.call(prefs);
                        },
                        span { class: "account-sample {style.as_str()}", aria_hidden: "true" }
                        "{style.label()}"
                    }
                }
            }
            div { class: "account-caption", "Color mode" }
            div { class: "account-modes", role: "group", aria_label: "Color mode",
                for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
                    button {
                        r#type: "button", class: "account-choice",
                        aria_pressed: cur_theme == mode,
                        onclick: move |_| {
                            let mut prefs = ctx.prefs.peek().clone();
                            prefs.theme = mode;
                            ctx.on_change.call(prefs);
                        },
                        "{mode.as_str()}"
                    }
                }
            }
            div { class: "account-caption", "Density" }
            div { class: "account-density", role: "group", aria_label: "Density",
                for density in [DensityMode::Loose, DensityMode::Normal, DensityMode::Dense] {
                    button {
                        r#type: "button", class: "account-choice",
                        aria_pressed: cur_density == density,
                        onclick: move |_| {
                            let mut prefs = ctx.prefs.peek().clone();
                            prefs.density = density;
                            ctx.on_change.call(prefs);
                        },
                        "{density.as_str()}"
                    }
                }
            }
            div { class: "account-caption", "Navigation" }
            div { class: "account-nav-mode", role: "group", aria_label: "Navigation bar position",
                for layout in [NavLayout::Top, NavLayout::Side] {
                    button {
                        r#type: "button", class: "account-choice",
                        aria_pressed: cur_nav == layout,
                        onclick: move |_| {
                            let mut prefs = ctx.prefs.peek().clone();
                            prefs.nav_layout = layout;
                            ctx.on_change.call(prefs);
                        },
                        "{layout.as_str()}"
                    }
                }
            }
            div { class: "account-caption", "Accent" }
            div { class: "account-hues", role: "group", aria_label: "Accent color",
                for &(hue, name) in swatches {
                    button {
                        r#type: "button",
                        class: "account-hue-dot",
                        title: "{name}",
                        aria_label: "Accent {name}",
                        aria_pressed: cur_locked && cur_hue == hue,
                        style: "--sw: hsl({hue} 65% 50%);",
                        onclick: move |_| {
                            let mut prefs = ctx.prefs.peek().clone();
                            prefs.hue_locked = true;
                            prefs.set_hue(hue);
                            ctx.on_change.call(prefs);
                        },
                    }
                }
                button {
                    r#type: "button",
                    class: "account-choice account-shuffle",
                    title: "Shuffle accent color on reload",
                    aria_pressed: !cur_locked,
                    onclick: move |_| {
                        let mut prefs = ctx.prefs.peek().clone();
                        prefs.hue_locked = false;
                        prefs.set_hue(prefs.accent_hue.wrapping_add(73));
                        ctx.on_change.call(prefs);
                    },
                    "Auto"
                }
            }
            div { class: "account-caption", "Zoom" }
            div { class: "account-zoom", role: "group", aria_label: "Interface zoom",
                button {
                    r#type: "button",
                    class: "account-choice",
                    aria_label: "Zoom out",
                    onclick: move |_| {
                        let mut prefs = ctx.prefs.peek().clone();
                        prefs.zoom_out();
                        ctx.on_change.call(prefs);
                    },
                    "−"
                }
                button {
                    r#type: "button",
                    class: "account-choice",
                    title: "Reset zoom to 100%",
                    onclick: move |_| {
                        let mut prefs = ctx.prefs.peek().clone();
                        prefs.reset_zoom();
                        ctx.on_change.call(prefs);
                    },
                    "{cur_zoom}%"
                }
                button {
                    r#type: "button",
                    class: "account-choice",
                    aria_label: "Zoom in",
                    onclick: move |_| {
                        let mut prefs = ctx.prefs.peek().clone();
                        prefs.zoom_in();
                        ctx.on_change.call(prefs);
                    },
                    "+"
                }
            }
        }
    }
}

#[component]
pub fn Header(
    title: String,
    #[allow(unused_variables)] icon: String,
    session: Option<SessionInfo>,
    nav_tabs: Vec<(String, String)>,
    #[props(default)] nav_icons: Vec<(String, String)>,
    #[props(default)] create_tabs: Vec<(String, String, String)>,
    #[props(default)] account_tabs: Vec<(String, String)>,
    active_tab: String,
    active_section: String,
    #[props(default)] nav_layout: NavLayout,
    #[props(default = false)] rail_collapsed: bool,
    on_toggle_rail: EventHandler<()>,
    on_tab: EventHandler<String>,
    on_open_services: EventHandler<()>,
    on_open_palette: EventHandler<()>,
) -> Element {
    let mut mobile_open = use_signal(|| false);
    let mut acct_sub = use_signal(|| false);
    use_effect(use_reactive((&active_section,), |_| {
        reveal_active_tab("#site-sections > .on");
    }));
    let user_label = session
        .as_ref()
        .and_then(|s| s.identity.user.clone())
        .unwrap_or_default();
    let sign_out_url = session
        .as_ref()
        .map(|s| s.sign_out_url.clone())
        .unwrap_or_else(|| {
            "/oauth2/sign_out?rd=https%3A%2F%2Fgate.bresilla.com%2Fauth%2Flogout".to_owned()
        });
    let login_url = session
        .as_ref()
        .map(|s| s.login_url.clone())
        .unwrap_or_else(|| "/oauth2/start?rd=/".to_owned());
    let first_tab = nav_tabs
        .first()
        .map(|(k, _)| k.clone())
        .unwrap_or_else(|| "overview".to_owned());

    let looks_summary = try_consume_context::<UiPrefsCtx>()
        .map(|ctx| {
            let p = ctx.prefs.read();
            format!("{} · {}", p.style.label(), p.theme.as_str())
        })
        .unwrap_or_default();

    let resolve_icon = |key: &str| -> String {
        nav_icons
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, ic)| ic.clone())
            .unwrap_or_else(|| nav_icon_for(key).to_owned())
    };

    let account_menu_body = rsx! {
        if acct_sub() {
            div { class: "acct-sub-head",
                button {
                    r#type: "button",
                    class: "acct-back-btn",
                    "data-keep-open": "1",
                    aria_label: "Back to account menu",
                    onmounted: move |ev| async move {
                        let _ = ev.set_focus(true).await;
                    },
                    onclick: move |e| {
                        e.stop_propagation();
                        acct_sub.set(false);
                    },
                    Icon { name: "chevron-left".to_owned(), size: 15 }
                }
                span { class: "acct-sub-title", "Looks" }
            }
            hr { class: "acct-sep" }
            AccountAppearance {}
        } else {
            span { class: "mute acct-user", "{user_label}" }
            hr { class: "acct-sep" }
            button {
                r#type: "button",
                class: "item acct-sub-trigger",
                "data-keep-open": "1",
                onclick: move |e| {
                    e.stop_propagation();
                    acct_sub.set(true);
                },
                Icon { name: "palette".to_owned(), size: 14 }
                span { "Looks" }
                if !looks_summary.is_empty() {
                    span { class: "acct-sub-val", "{looks_summary}" }
                }
                Icon { name: "chevron-right".to_owned(), size: 14, class: "acct-sub-chev".to_owned() }
            }
            if !account_tabs.is_empty() {
                hr { class: "acct-sep" }
                for (akey, alabel) in account_tabs {
                    {
                        let k = akey.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "item",
                                aria_current: if active_tab == k || active_section == k { "page" },
                                onclick: move |_| {
                                    mobile_open.set(false);
                                    on_tab.call(k.clone());
                                },
                                Icon { name: match akey.as_str() {
                                    "ssh" | "sshkeys" | "tokens" | "keys" => "key",
                                    "stars" => "star",
                                    "search" => "search",
                                    "artifacts" => "activity",
                                    "admin" | "ops" | "inspector" => "shield",
                                    "mirrors" | "radicle" => "repo",
                                    _ => "settings",
                                }.to_owned(), size: 14 }
                                span { "{alabel}" }
                            }
                        }
                    }
                }
            }
            hr { class: "acct-sep" }
            a { class: "item", href: "{sign_out_url}",
                Icon { name: "sign-out".to_owned(), size: 14 }
                "Sign out"
            }
        }
    };

    if nav_layout == NavLayout::Top {
        return rsx! {
            header { class: "site-top",
                button {
                    r#type: "button",
                    class: "site-logo site-switch-btn",
                    aria_label: "Switch website",
                    title: "Switch website",
                    onclick: move |_| on_open_services.call(()),
                    dangerous_inner_html: "{BRESILLA_LOGO_SVG}"
                }
                a {
                    href: "/",
                    onclick: move |e| {
                        e.prevent_default();
                        mobile_open.set(false);
                        on_tab.call(first_tab.clone());
                    },
                    "{title}"
                }
                button {
                    r#type: "button",
                    class: "site-nav-toggle",
                    aria_label: "Main navigation",
                    aria_controls: "site-sections",
                    aria_expanded: if mobile_open() { "true" } else { "false" },
                    onclick: move |_| mobile_open.set(!mobile_open()),
                    "☰"
                }
                nav { id: "site-sections", aria_label: "Main navigation",
                    for (key, label) in nav_tabs {
                        {
                            let k = key.clone();
                            let cls = if active_section == key { "on" } else { "" };
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "{cls}",
                                    aria_current: if active_section == key { "location" },
                                    onclick: move |_| {
                                        mobile_open.set(false);
                                        on_tab.call(k.clone());
                                    },
                                    span { class: "label", "{label}" }
                                }
                            }
                        }
                    }
                }
                div { class: "site-signal", aria_hidden: "true" }
                div { class: "who",
                    button {
                        r#type: "button",
                        class: "site-search-btn",
                        title: "Command palette (Ctrl+K or /)",
                        aria_label: "Open command palette",
                        onclick: move |_| on_open_palette.call(()),
                        Icon { name: "search".to_owned(), size: 14 }
                        span { class: "label", "Search" }
                        kbd { "Ctrl K" }
                    }
                    if !user_label.is_empty() {
                        if !create_tabs.is_empty() {
                            details { class: "site-account nav-create",
                                summary { aria_label: "Create new", title: "Create…",
                                    Icon { name: "plus".to_owned(), size: 16 }
                                }
                                div {
                                    for (ckey, clabel, cicon) in create_tabs {
                                        {
                                            let k = ckey.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "item",
                                                    aria_current: if active_tab == k { "page" },
                                                    onclick: move |_| {
                                                        mobile_open.set(false);
                                                        on_tab.call(k.clone());
                                                    },
                                                    Icon { name: cicon.clone(), size: 14 }
                                                    span { "{clabel}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        details {
                            class: "site-account",
                            ontoggle: move |_| {
                                if *acct_sub.peek() {
                                    acct_sub.set(false);
                                }
                            },
                            summary { aria_label: "{user_label} account", title: "Account & Looks",
                                Icon { name: "user".to_owned(), size: 18 }
                            }
                            div { {account_menu_body} }
                        }
                    } else {
                        a { class: "item", href: "{login_url}", "Sign in" }
                        details { class: "site-account",
                            summary { aria_label: "Looks", title: "Looks",
                                Icon { name: "palette".to_owned(), size: 18 }
                            }
                            div {
                                div { class: "acct-sub-head",
                                    span { class: "acct-sub-title", "Looks" }
                                }
                                hr { class: "acct-sep" }
                                AccountAppearance {}
                            }
                        }
                    }
                }
            }
        };
    }

    rsx! {
        if mobile_open() {
            div {
                class: "rail-backdrop",
                onclick: move |e| {
                    e.stop_propagation();
                    mobile_open.set(false);
                },
            }
        }
        header { class: if rail_collapsed { "site-rail collapsed" } else { "site-rail" },
            div { class: "rail-head",
                button {
                    r#type: "button",
                    class: "site-nav-toggle",
                    aria_label: "Main navigation",
                    aria_controls: "site-sections",
                    aria_expanded: if mobile_open() { "true" } else { "false" },
                    onclick: move |_| mobile_open.set(!mobile_open()),
                    "☰"
                }
                button {
                    r#type: "button",
                    class: "site-logo site-switch-btn",
                    aria_label: "Switch website",
                    title: "Switch website",
                    onclick: move |_| on_open_services.call(()),
                    dangerous_inner_html: "{BRESILLA_LOGO_SVG}"
                }
                a {
                    class: "rail-brand",
                    href: "/",
                    onclick: move |e| {
                        e.prevent_default();
                        mobile_open.set(false);
                        on_tab.call(first_tab.clone());
                    },
                    "{title}"
                }
                button {
                    r#type: "button",
                    class: "rail-collapse-btn",
                    aria_label: if rail_collapsed { "Expand sidebar" } else { "Collapse sidebar" },
                    title: if rail_collapsed { "Expand sidebar" } else { "Collapse sidebar" },
                    onclick: move |_| on_toggle_rail.call(()),
                    Icon { name: "sidebar".to_owned(), size: 15 }
                }
            }

            nav { id: "site-sections", aria_label: "Main navigation",
                for (key, label) in nav_tabs {
                    {
                        let k = key.clone();
                        let ic = resolve_icon(&key);
                        let cls = if active_section == key { "on" } else { "" };
                        rsx! {
                            button {
                                r#type: "button",
                                class: "{cls}",
                                title: "{label}",
                                aria_current: if active_section == key { "location" },
                                onclick: move |_| {
                                    mobile_open.set(false);
                                    on_tab.call(k.clone());
                                },
                                Icon { name: ic, size: 16 }
                                span { class: "label", "{label}" }
                            }
                        }
                    }
                }
            }

            if !user_label.is_empty() && !create_tabs.is_empty() {
                div { class: "rail-create",
                    details { class: "site-account nav-create",
                        summary { aria_label: "Create new", title: "Create…",
                            Icon { name: "plus".to_owned(), size: 16 }
                            span { class: "label", "Create" }
                            Icon { name: "chevron-right".to_owned(), size: 13, class: "rail-chev".to_owned() }
                        }
                        div {
                            for (ckey, clabel, cicon) in create_tabs {
                                {
                                    let k = ckey.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "item",
                                            aria_current: if active_tab == k { "page" },
                                            onclick: move |_| {
                                                mobile_open.set(false);
                                                on_tab.call(k.clone());
                                            },
                                            Icon { name: cicon.clone(), size: 14 }
                                            span { "{clabel}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "site-signal", aria_hidden: "true" }

            div { class: "who",
                button {
                    r#type: "button",
                    class: "site-search-btn",
                    title: "Command palette (Ctrl+K or /)",
                    aria_label: "Open command palette",
                    onclick: move |_| on_open_palette.call(()),
                    Icon { name: "search".to_owned(), size: 15 }
                    span { class: "label", "Search" }
                    kbd { "Ctrl K" }
                }
                if !user_label.is_empty() {
                    details {
                        class: "site-account rail-account",
                        ontoggle: move |_| {
                            if *acct_sub.peek() {
                                acct_sub.set(false);
                            }
                        },
                        summary { aria_label: "{user_label} account", title: "{user_label}",
                            Icon { name: "user".to_owned(), size: 16 }
                            span { class: "label", "{user_label}" }
                            Icon { name: "chevron-right".to_owned(), size: 13, class: "rail-chev".to_owned() }
                        }
                        div { {account_menu_body} }
                    }
                } else {
                    a { class: "item rail-signin", href: "{login_url}", title: "Sign in",
                        Icon { name: "user".to_owned(), size: 16 }
                        span { class: "label", "Sign in" }
                    }
                    details { class: "site-account rail-account",
                        summary { aria_label: "Looks", title: "Looks",
                            Icon { name: "palette".to_owned(), size: 16 }
                            span { class: "label", "Looks" }
                            Icon { name: "chevron-right".to_owned(), size: 13, class: "rail-chev".to_owned() }
                        }
                        div {
                            div { class: "acct-sub-head",
                                span { class: "acct-sub-title", "Looks" }
                            }
                            hr { class: "acct-sep" }
                            AccountAppearance {}
                        }
                    }
                }
            }
        }
    }
}

fn palette_text(text: &str, query: &str, label: bool) -> Element {
    if query.trim().is_empty() {
        return rsx! { "{text}" };
    }
    rsx! {
        for (part, hit) in halo_core::palette::match_parts(text, query, label) {
            if hit {
                mark { "{part}" }
            } else {
                "{part}"
            }
        }
    }
}

#[component]
pub fn CommandPalette(
    palette: Signal<PaletteState>,
    current_tab: String,
    on_close: EventHandler<()>,
    on_navigate_tab: EventHandler<String>,
    on_action: EventHandler<String>,
) -> Element {
    let state = palette();
    use_effect(use_reactive(
        (&state.open, &state.selected, &state.query),
        |(open, selected, _)| {
            if open && selected == 0 {
                if let Some(list) = web_sys::window()
                    .and_then(|window| window.document())
                    .and_then(|doc| doc.get_element_by_id("site-results"))
                {
                    list.set_scroll_top(0);
                }
            } else if open {
                reveal_result(".site-palette-item.active");
            }
        },
    ));
    if !state.open {
        return rsx! {};
    }
    let filtered: Vec<_> = state.filtered().into_iter().cloned().collect();
    let selected = state.selected;
    let total = filtered.len();
    let has_selection = selected < total;
    let searching = !state.query.trim().is_empty();
    let services_only = state.mode == PaletteMode::Services;
    let group_label = |k: PaletteKind| -> &'static str {
        match k {
            PaletteKind::Route => "Current app",
            PaletteKind::Entity => "Jump to",
            PaletteKind::Service => "Websites",
            PaletteKind::Action => "Actions",
        }
    };
    let mut last_group: Option<PaletteKind> = None;

    rsx! {
        ModalLayer {
            class: "site-palette-backdrop",
            label: if services_only { "Switch website" } else { "Command palette" },
            on_close: on_close,
            div {
                class: "site-palette",
                onclick: move |e| e.stop_propagation(),
                div { class: "site-palette-head",
                    Icon { name: if services_only { "globe".to_owned() } else { "search".to_owned() }, size: 16 }
                    input {
                        class: "site-palette-input",
                        role: "combobox",
                        aria_autocomplete: "list",
                        autocomplete: "off",
                        spellcheck: "false",
                        aria_label: if services_only { "Find a website" } else { "Find a command" },
                        aria_expanded: "true",
                        aria_controls: "site-results",
                        aria_activedescendant: if has_selection { "site-result-{selected}" },
                        r#type: "search",
                        placeholder: if services_only { "Find a website…" } else { "Search or jump to…" },
                        autofocus: true,
                        value: "{state.query}",
                        oninput: move |e| {
                            palette.write().set_query(e.value());
                        },
                        onkeydown: move |e| {
                            if e.data.is_composing() {
                                return;
                            }
                            match e.key() {
                                Key::Escape => {
                                    e.prevent_default();
                                    on_close.call(());
                                }
                                Key::ArrowDown => {
                                    e.prevent_default();
                                    palette.write().move_down();
                                }
                                Key::ArrowUp => {
                                    e.prevent_default();
                                    palette.write().move_up();
                                }
                                Key::Enter => {
                                    e.prevent_default();
                                    if let Some(item) = palette().active_item().cloned() {
                                        if let Some(tab) = item.target.strip_prefix("tab:") {
                                            on_navigate_tab.call(tab.to_owned());
                                            on_close.call(());
                                        } else if let Some(act) = item.target.strip_prefix("action:") {
                                            on_action.call(act.to_owned());
                                            on_close.call(());
                                        } else if let Some(win) = web_sys::window() {
                                            let _ = win.location().set_href(&item.target);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    button { r#type: "button", class: "site-palette-kbd", aria_label: "Close", onclick: move |_| on_close.call(()),
                        span { "Esc" }
                        span { "Close" }
                    }
                }
                div { class: "site-palette-count", role: "status", aria_atomic: "true",
                    if searching && total == 1 { "1 result" }
                    else if searching { "{total} results" }
                }
                div { class: "site-palette-list", id: "site-results", role: "listbox", aria_label: if services_only { "Websites" } else { "Commands" },
                    if filtered.is_empty() {
                        div { class: "site-palette-empty",
                            Icon { name: "search".to_owned(), size: 22 }
                            b { if services_only { "No matching websites" } else { "No matching commands" } }
                            span { "Try a shorter name or another keyword." }
                        }
                    } else {
                        for (idx, item) in filtered.into_iter().enumerate() {
                            {
                                let show_header = !searching && last_group != Some(item.kind);
                                last_group = Some(item.kind);
                                let glabel = group_label(item.kind);
                                let cls = if idx == selected { "site-palette-item active" } else { "site-palette-item" };
                                let target = item.target.clone();
                                rsx! {
                                    if show_header {
                                        div { class: "site-palette-group", role: "presentation", "{glabel}" }
                                    }
                                    if let Some(tab_name) = target.strip_prefix("tab:") {
                                        {
                                            let t = tab_name.to_owned();
                                            let current = item.is_current || tab_name == current_tab;
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "{cls}",
                                                    id: "site-result-{idx}",
                                                    role: "option",
                                                    tabindex: "-1",
                                                    aria_current: if current { "page" },
                                                    aria_selected: idx == selected,
                                                    onclick: move |_| {
                                                        on_navigate_tab.call(t.clone());
                                                        on_close.call(());
                                                    },
                                                    Icon { name: item.icon.clone(), size: 16 }
                                                    span { class: "site-palette-name", {palette_text(&item.label, &state.query, true)} }
                                                    if !item.description.is_empty() {
                                                        span { class: "site-palette-desc", {palette_text(&item.description, &state.query, false)} }
                                                    }
                                                    if current {
                                                        span { class: "site-palette-here", "Current" }
                                                    }
                                                }
                                            }
                                        }
                                    } else if let Some(act_name) = target.strip_prefix("action:") {
                                        {
                                            let a = act_name.to_owned();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "{cls}",
                                                    id: "site-result-{idx}",
                                                    role: "option",
                                                    tabindex: "-1",
                                                    aria_selected: idx == selected,
                                                    onclick: move |_| {
                                                        on_action.call(a.clone());
                                                        on_close.call(());
                                                    },
                                                    Icon { name: item.icon.clone(), size: 16 }
                                                    span { class: "site-palette-name", {palette_text(&item.label, &state.query, true)} }
                                                    span { class: "site-palette-desc", {palette_text(&item.description, &state.query, false)} }
                                                }
                                            }
                                        }
                                    } else {
                                        {
                                            let host = target
                                                .trim_start_matches("https://")
                                                .trim_start_matches("http://")
                                                .split('/')
                                                .next()
                                                .unwrap_or("");
                                            rsx! {
                                                a {
                                                    class: "{cls}",
                                                    id: "site-result-{idx}",
                                                    role: "option",
                                                    tabindex: "-1",
                                                    aria_selected: idx == selected,
                                                    href: "{target}",
                                                    aria_current: if item.is_current && services_only { "page" },
                                                    Icon { name: item.icon.clone(), size: 16 }
                                                    span { class: "site-palette-name", {palette_text(&item.label, &state.query, true)} }
                                                    span { class: "site-palette-desc", {palette_text(&item.description, &state.query, false)} }
                                                    span { class: "site-palette-meta",
                                                        if item.is_current {
                                                            span { class: "site-palette-here", "This site" }
                                                        } else {
                                                            "{host}"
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
                div { class: "site-palette-foot",
                    span { kbd { "↑" } kbd { "↓" } " Navigate" }
                    span { kbd { "Enter" } if services_only { " Open" } else { " Select" } }
                    if has_selection { span { class: "site-palette-position", "{selected + 1} / {total}" } }
                }
            }
        }
    }
}

/// Shared SSH keys management panel wired to `/bff/v1/ssh-keys`.
#[component]
pub fn SshKeysPanel(transport: BrowserTransport, on_flash: EventHandler<Flash>) -> Element {
    let mut keys = use_signal(Vec::<SshKeyItem>::new);
    let mut title = use_signal(String::new);
    let mut pubkey = use_signal(String::new);
    let mut loaded = use_signal(|| false);

    let t_load = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let client = t_load.clone();
            spawn(async move {
                if let Ok(list) = client.list_ssh_keys().await {
                    keys.set(list);
                }
            });
        }
    });

    let t_add = transport.clone();
    rsx! {
        section { class: "set",
            h3 { "SSH Keys" }
            div { class: "body",
                div { class: "fields",
                    label { "Title" }
                    input {
                        placeholder: "laptop-ed25519",
                        value: "{title}",
                        oninput: move |e| title.set(e.value()),
                    }
                    label { "Public key" }
                    input {
                        placeholder: "ssh-ed25519 AAAA...",
                        value: "{pubkey}",
                        oninput: move |e| pubkey.set(e.value()),
                    }
                }
                div { class: "tb", style: "margin-top: 10px;",
                    button {
                        r#type: "button",
                        class: "primary",
                        onclick: move |_| {
                            let client = t_add.clone();
                            let req = CreateSshKeyReq {
                                title: title(),
                                public_key: pubkey(),
                            };
                            spawn(async move {
                                match client.add_ssh_key(&req).await {
                                    Ok(item) => {
                                        keys.write().push(item);
                                        title.set(String::new());
                                        pubkey.set(String::new());
                                        on_flash.call(Flash::success("SSH key registered"));
                                    }
                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                }
                            });
                        },
                        "Add SSH Key"
                    }
                }
                if keys().is_empty() {
                    EmptyState {
                        icon: "key".to_owned(),
                        title: "No SSH keys registered".to_owned(),
                        hint: "Add a public SSH key above to authenticate over Git or SSH.".to_owned(),
                    }
                } else {
                    div { class: "scroll",
                        table { class: "record-table",
                            thead {
                                tr { th { "Title" } th { "Fingerprint" } th { "Type" } th { "" } }
                            }
                            tbody {
                                for k in keys() {
                                    {
                                        let id = k.id.clone();
                                        let client = transport.clone();
                                        rsx! {
                                            tr {
                                                td { "data-label": "Title", "{k.title}" }
                                                td { "data-label": "Fingerprint", code { "{k.fingerprint}" } }
                                                td { "data-label": "Type", "{k.key_type}" }
                                                td { "data-label": "", class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let del_id = id.clone();
                                                            let c = client.clone();
                                                            spawn(async move {
                                                                match c.delete_ssh_key(&del_id).await {
                                                                    Ok(res) => {
                                                                        keys.write().retain(|x| x.id != del_id);
                                                                        on_flash.call(Flash::success(res.message));
                                                                    }
                                                                    Err(err) => on_flash.call(Flash::error(err.message)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::dioxus_core::{NoOpMutations, ScopeId};
    use std::cell::Cell;

    thread_local! {
        static LOADED: Cell<bool> = const { Cell::new(false) };
    }

    #[component]
    fn LoadingPage() -> Element {
        if LOADED.get() {
            rsx! { PageBand { title: "Page", icon: "", on_tab: move |_: String| {} } }
        } else {
            rsx! { PageBand { title: "Page", icon: "" } }
        }
    }

    #[test]
    fn page_band_gains_a_tab_handler_and_refreshes() {
        let mut dom = VirtualDom::new(LoadingPage);
        dom.rebuild_in_place();
        LOADED.set(true);
        for _ in 0..3 {
            dom.mark_dirty(ScopeId::APP);
            dom.render_immediate(&mut NoOpMutations);
        }
    }
}

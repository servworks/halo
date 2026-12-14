//! Shared Dioxus UI kit primitives driven by `halo-protocol::tokens` and `halo-core`.

use crate::web::BrowserTransport;
use dioxus::prelude::*;
use halo_core::{HaloTransportExt, PaletteState, UiPrefs, format::bar_state};
use halo_protocol::{
    CreateSshKeyReq, Flash, FlashKind, SessionInfo, SshKeyItem, StatusTone,
    tokens::{BRESILLA_LOGO_SVG, icon_path},
};

pub fn copy_to_clipboard(text: &str) {
    if let Some(win) = web_sys::window() {
        let nav = win.navigator();
        let _ = nav.clipboard().write_text(text);
    }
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

#[component]
pub fn PageBand(
    title: String,
    icon: String,
    #[props(default)] crumbs: Vec<(String, String)>,
    #[props(default)] small: Option<String>,
    #[props(default)] summary: Option<Element>,
    #[props(default)] tabs: Vec<BandTab>,
    #[props(default)] on_crumb: Option<EventHandler<String>>,
    #[props(default)] on_tab: Option<EventHandler<String>>,
) -> Element {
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
                                if let Some(handler) = on_crumb {
                                    a {
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            handler.call(tgt.clone());
                                        },
                                        "{label}"
                                    }
                                } else {
                                    a { href: "{target}", "{label}" }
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
                                    aria_current: if t.active { "page" } else { "" },
                                    onclick: move |_| {
                                        if let Some(handler) = on_tab {
                                            handler.call(tid.clone());
                                        }
                                    },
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

/// Reads server Unix epoch seconds from `<meta name="halo-now">` injected by `halo-bff`.
pub fn page_now_secs() -> i64 {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector("meta[name='halo-now']").ok().flatten())
        .and_then(|el| el.get_attribute("content"))
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
}

#[component]
pub fn CopyButton(text: String, #[props(default = "Copy".to_owned())] title: String) -> Element {
    let mut copied = use_signal(|| false);
    let cls = if copied() { "iconbtn done" } else { "iconbtn" };
    rsx! {
        button {
            r#type: "button",
            class: "{cls}",
            title: "{title}",
            aria_label: "{title}",
            onclick: move |_| {
                if let Some(win) = web_sys::window() {
                    let clip = win.navigator().clipboard();
                    let _ = clip.write_text(&text);
                    copied.set(true);
                    use wasm_bindgen::JsCast;
                    let cb = wasm_bindgen::closure::Closure::once_into_js(move || {
                        copied.set(false);
                    });
                    let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(
                        cb.as_ref().unchecked_ref(),
                        1200,
                    );
                }
            },
            Icon { name: if copied() { "check".to_owned() } else { "copy".to_owned() }, size: 15 }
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
            button { class: "ghost small", onclick: move |_| on_dismiss.call(()), "dismiss" }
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
            span { class: "row",
                button {
                    class: "danger small",
                    onclick: move |_| {
                        armed.set(false);
                        on_confirm.call(());
                    },
                    "confirm {label}"
                }
                button {
                    class: "ghost small",
                    onclick: move |_| armed.set(false),
                    "cancel"
                }
            }
        }
    } else {
        rsx! {
            button {
                class: "{class}",
                onclick: move |_| armed.set(true),
                "{label}"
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
    #[props(default)] create_tabs: Vec<(String, String, String)>,
    #[props(default)] account_tabs: Vec<(String, String)>,
    active_tab: String,
    on_tab: EventHandler<String>,
    on_open_palette: EventHandler<()>,
    #[allow(unused_variables)] prefs: Signal<UiPrefs>,
    #[allow(unused_variables)] on_prefs_change: EventHandler<UiPrefs>,
) -> Element {
    let mut mobile_open = use_signal(|| false);
    let user_label = session
        .as_ref()
        .and_then(|s| s.identity.user.clone())
        .unwrap_or_default();
    let sign_out_url = session
        .as_ref()
        .map(|s| s.sign_out_url.clone())
        .unwrap_or_else(|| {
            "/oauth2/sign_out?rd=https%3A%2F%2Fgate.bresilla.com%2Fui%2Flogout".to_owned()
        });
    let login_url = session
        .as_ref()
        .map(|s| s.login_url.clone())
        .unwrap_or_else(|| "/oauth2/start?rd=/".to_owned());
    let first_tab = nav_tabs
        .first()
        .map(|(k, _)| k.clone())
        .unwrap_or_else(|| "overview".to_owned());

    rsx! {
        header {
            button {
                r#type: "button",
                class: "site-logo site-switch-btn",
                aria_label: "Switch service",
                title: "Switch service (Ctrl+K)",
                onclick: move |_| on_open_palette.call(()),
                dangerous_inner_html: "{BRESILLA_LOGO_SVG}"
            }
            a {
                href: "/",
                onclick: move |e| {
                    e.prevent_default();
                    on_tab.call(first_tab.clone());
                },
                "{title}"
            }
            nav { id: "site-sections", aria_label: "Main navigation",
                for (key, label) in nav_tabs {
                    {
                        let k = key.clone();
                        let cls = if active_tab == key { "on" } else { "" };
                        rsx! {
                            button {
                                r#type: "button",
                                class: "{cls}",
                                aria_current: if active_tab == key { "location" } else { "" },
                                onclick: move |_| {
                                    mobile_open.set(false);
                                    on_tab.call(k.clone());
                                },
                                "{label}"
                            }
                        }
                    }
                }
            }
            div { class: "who",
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
                                                onclick: move |_| on_tab.call(k.clone()),
                                                Icon { name: cicon.clone(), size: 14 }
                                                span { "{clabel}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    details { class: "site-account",
                        summary { aria_label: "{user_label} account",
                            Icon { name: "user".to_owned(), size: 18 }
                        }
                        div {
                            span { class: "mute", "{user_label}" }
                            if !account_tabs.is_empty() {
                                hr { class: "acct-sep" }
                                for (akey, alabel) in account_tabs {
                                    {
                                        let k = akey.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "item",
                                                onclick: move |_| on_tab.call(k.clone()),
                                                "{alabel}"
                                            }
                                        }
                                    }
                                }
                                hr { class: "acct-sep" }
                            }
                            a { class: "item", href: "{sign_out_url}", "Sign out" }
                        }
                    }
                } else {
                    a { class: "item", href: "{login_url}", "Sign in" }
                }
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
        }
    }
}

#[component]
pub fn CommandPalette(
    palette: Signal<PaletteState>,
    on_close: EventHandler<()>,
    on_navigate_tab: EventHandler<String>,
) -> Element {
    let state = palette();
    if !state.open {
        return rsx! {};
    }
    let filtered: Vec<_> = state.filtered().into_iter().cloned().collect();
    let selected = state.selected;
    rsx! {
        div {
            class: "site-palette-backdrop",
            "open": "true",
            onclick: move |_| on_close.call(()),
            div {
                class: "site-palette",
                onclick: move |e| e.stop_propagation(),
                div { class: "site-palette-head",
                    Icon { name: "search".to_owned(), size: 16 }
                    input {
                        class: "site-palette-input",
                        r#type: "search",
                        placeholder: "Search…",
                        autofocus: true,
                        value: "{state.query}",
                        oninput: move |e| {
                            palette.write().set_query(e.value());
                        },
                        onkeydown: move |e| {
                            match e.key() {
                                Key::Escape => on_close.call(()),
                                Key::ArrowDown => palette.write().move_down(),
                                Key::ArrowUp => palette.write().move_up(),
                                Key::Enter => {
                                    if let Some(item) = palette().active_item().cloned() {
                                        if item.target.starts_with("tab:") {
                                            on_navigate_tab.call(item.target.trim_start_matches("tab:").to_owned());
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
                    span { class: "site-palette-kbd", "Esc" }
                }
                div { class: "site-palette-list", role: "listbox", aria_label: "Services",
                    if filtered.is_empty() {
                        div { class: "site-palette-empty", "No matching services" }
                    } else {
                        div { class: "site-palette-group", "Overlay · NetBird" }
                        for (idx, item) in filtered.into_iter().enumerate() {
                            {
                                let cls = if idx == selected { "site-palette-item active" } else { "site-palette-item" };
                                let target = item.target.clone();
                                if target.starts_with("tab:") {
                                    let tab_name = target.trim_start_matches("tab:").to_owned();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "{cls}",
                                            onclick: move |_| {
                                                on_navigate_tab.call(tab_name.clone());
                                                on_close.call(());
                                            },
                                            Icon { name: item.icon.clone(), size: 16 }
                                            span { class: "site-palette-name", "{item.label}" }
                                            span { class: "site-palette-desc", "{item.description}" }
                                        }
                                    }
                                } else {
                                    let host = target
                                        .trim_start_matches("https://")
                                        .trim_start_matches("http://")
                                        .split('/')
                                        .next()
                                        .unwrap_or("");
                                    rsx! {
                                        a {
                                            class: "{cls}",
                                            href: "{target}",
                                            aria_current: if item.is_current { "page" } else { "" },
                                            Icon { name: item.icon.clone(), size: 16 }
                                            span { class: "site-palette-name", "{item.label}" }
                                            span { class: "site-palette-desc", "{item.description}" }
                                            span { class: "site-palette-meta",
                                                if item.is_current {
                                                    span { class: "site-palette-here", "here" }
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
                    div { class: "empty", "No SSH keys registered." }
                } else {
                    table {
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
                                            td { "{k.title}" }
                                            td { code { "{k.fingerprint}" } }
                                            td { "{k.key_type}" }
                                            td { class: "num",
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

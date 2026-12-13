//! Thin Dioxus UI kit primitives driven by `halo-protocol::tokens` and `halo-core`.

use crate::api::BrowserHaloApi;
use dioxus::prelude::*;
use halo_core::{HaloApi, PaletteState, UiPrefs, format::bar_state};
use halo_protocol::{
    AppKind, CreateSshKeyReq, Flash, FlashKind, SessionInfo, SshKeyItem, StatusTone,
    tokens::icon_path,
};

#[component]
pub fn Icon(name: String, #[props(default = 16)] size: u16) -> Element {
    let inner = icon_path(&name);
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.8",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            dangerous_inner_html: "{inner}"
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
        span { class: "mute", "{pct}%" }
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
    app: AppKind,
    session: Option<SessionInfo>,
    nav_tabs: Vec<(String, String)>,
    active_tab: String,
    on_tab: EventHandler<String>,
    on_open_palette: EventHandler<()>,
    prefs: Signal<UiPrefs>,
    on_prefs_change: EventHandler<UiPrefs>,
) -> Element {
    let mut show_theme = use_signal(|| false);
    let user_label = session
        .as_ref()
        .and_then(|s| s.identity.user.clone())
        .unwrap_or_default();
    let sign_out_url = session
        .as_ref()
        .map(|s| s.sign_out_url.clone())
        .unwrap_or_else(|| "/oauth2/sign_out".to_owned());
    let login_url = session
        .as_ref()
        .map(|s| s.login_url.clone())
        .unwrap_or_else(|| "/oauth2/start?rd=/".to_owned());

    rsx! {
        header { class: "halo-header",
            button {
                class: "ghost small",
                title: "Switch service (Ctrl+K)",
                onclick: move |_| on_open_palette.call(()),
                Icon { name: app.default_icon().to_owned(), size: 18 }
            }
            a { class: "brand", href: "/", "{app.title()}" }
            nav {
                for (key, label) in nav_tabs {
                    {
                        let k = key.clone();
                        let cls = if active_tab == key { "nav-link on" } else { "nav-link" };
                        rsx! {
                            button {
                                class: "{cls}",
                                onclick: move |_| on_tab.call(k.clone()),
                                "{label}"
                            }
                        }
                    }
                }
            }
            div { class: "who",
                button {
                    class: "item",
                    onclick: move |_| on_open_palette.call(()),
                    Icon { name: "search".to_owned(), size: 14 }
                    "Ctrl+K"
                }
                button {
                    class: "item",
                    onclick: move |_| show_theme.set(!show_theme()),
                    "Theme"
                }
                if !user_label.is_empty() {
                    span { class: "mute", "{user_label}" }
                    a { class: "item", href: "{sign_out_url}", "Sign out" }
                } else {
                    a { class: "item", href: "{login_url}", "Sign in" }
                }
            }
        }
        if show_theme() {
            div { class: "card", style: "max-width: 520px; margin: 12px auto;",
                div { class: "tb",
                    b { "Appearance" }
                    div { class: "spacer" }
                    button { class: "ghost small", onclick: move |_| show_theme.set(false), "Close" }
                }
                div { class: "row",
                    button {
                        class: "ghost small",
                        onclick: move |_| {
                            let mut next = prefs();
                            next.theme = next.theme.cycle();
                            on_prefs_change.call(next);
                        },
                        "Mode: {prefs().theme.as_str()}"
                    }
                    label { class: "mute", "Hue ({prefs().accent_hue}°)" }
                    input {
                        r#type: "range",
                        min: "0",
                        max: "359",
                        value: "{prefs().accent_hue}",
                        oninput: move |e| {
                            if let Ok(h) = e.value().parse::<u16>() {
                                let mut next = prefs();
                                next.set_hue(h);
                                on_prefs_change.call(next);
                            }
                        }
                    }
                    button {
                        class: "ghost small",
                        onclick: move |_| {
                            let mut next = prefs();
                            next.zoom_out();
                            on_prefs_change.call(next);
                        },
                        "-"
                    }
                    span { class: "mute", "{prefs().zoom_pct}%" }
                    button {
                        class: "ghost small",
                        onclick: move |_| {
                            let mut next = prefs();
                            next.zoom_in();
                            on_prefs_change.call(next);
                        },
                        "+"
                    }
                }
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
            onclick: move |_| on_close.call(()),
            div {
                class: "site-palette",
                onclick: move |e| e.stop_propagation(),
                div { class: "site-palette-head",
                    Icon { name: "search".to_owned(), size: 16 }
                    input {
                        class: "site-palette-input",
                        placeholder: "Jump to Servworks service or tab...",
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
                    button { class: "ghost small", onclick: move |_| on_close.call(()), "Esc" }
                }
                div { class: "site-palette-list",
                    if filtered.is_empty() {
                        div { class: "empty", "No matching services or routes" }
                    } else {
                        for (idx, item) in filtered.into_iter().enumerate() {
                            {
                                let cls = if idx == selected { "site-palette-item active" } else { "site-palette-item" };
                                let target = item.target.clone();
                                if target.starts_with("tab:") {
                                    let tab_name = target.trim_start_matches("tab:").to_owned();
                                    rsx! {
                                        button {
                                            class: "{cls}",
                                            onclick: move |_| {
                                                on_navigate_tab.call(tab_name.clone());
                                                on_close.call(());
                                            },
                                            Icon { name: item.icon.clone(), size: 16 }
                                            span { "{item.label}" }
                                            span { class: "mute", "{item.description}" }
                                        }
                                    }
                                } else {
                                    rsx! {
                                        a {
                                            class: "{cls}",
                                            href: "{target}",
                                            Icon { name: item.icon.clone(), size: 16 }
                                            span { "{item.label}" }
                                            span { class: "mute", "{item.description}" }
                                            if item.is_current {
                                                span { class: "site-palette-meta", "here" }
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

/// Shared SSH keys management panel wired to `/bff/v1/ssh-keys` across all 6 backend services.
#[component]
pub fn SshKeysPanel(api: BrowserHaloApi, on_flash: EventHandler<Flash>) -> Element {
    let mut keys = use_signal(Vec::<SshKeyItem>::new);
    let mut title = use_signal(String::new);
    let mut pubkey = use_signal(String::new);
    let mut loaded = use_signal(|| false);

    let api_load = api.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let client = api_load.clone();
            spawn(async move {
                if let Ok(list) = client.list_ssh_keys().await {
                    keys.set(list);
                }
            });
        }
    });

    let api_add = api.clone();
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
                            let client = api_add.clone();
                            let req = CreateSshKeyReq {
                                title: title(),
                                public_key: pubkey(),
                            };
                            spawn(async move {
                                match client.add_ssh_key(req).await {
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
                                    let client = api.clone();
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
                                                            match c.delete_ssh_key(del_id.clone()).await {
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

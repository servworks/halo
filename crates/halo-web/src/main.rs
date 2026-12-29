//! Generic Dioxus WASM SPA entrypoint dispatching dynamically to compiled or external Halo plugins.

mod external;
mod registry;

use dioxus::prelude::*;
use external::ExternalPluginView;
use halo_core::{
    DensityMode, HaloTransportExt, NavLayout, PaletteItem, PaletteKind, PaletteState, StylePreset,
    ThemeMode, UiPrefs,
};
use halo_plugin::{
    kit::{
        CommandPalette, DynamicPaletteCtx, Header, PluginShortcutsCtx, ShortcutHint,
        ShortcutsModal, ToastItem, ToastStack, UiPrefsCtx,
    },
    web::{BrowserTransport, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, normalize_plugin_id};
use registry::WebPluginRegistry;
use wasm_bindgen::{JsCast, closure::Closure};

fn main() {
    #[cfg(target_arch = "wasm32")]
    dioxus::launch(App);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = App;
}

fn detect_app() -> String {
    if let Some(doc) = web_sys::window().and_then(|w| w.document())
        && let Ok(Some(el)) = doc.query_selector("meta[name='halo-app']")
        && let Some(content) = el.get_attribute("content")
    {
        let norm = normalize_plugin_id(&content);
        if !norm.is_empty() {
            return norm;
        }
    }
    "info".to_owned()
}

fn load_prefs() -> UiPrefs {
    let mut prefs = UiPrefs::default();
    let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return prefs;
    };
    prefs.style = root
        .get_attribute("data-style")
        .and_then(|s| StylePreset::parse(&s))
        .unwrap_or_default();
    prefs.density = root
        .get_attribute("data-density")
        .and_then(|s| DensityMode::parse(&s))
        .unwrap_or_default();
    prefs.theme = match root.get_attribute("data-theme").as_deref() {
        Some("light") => ThemeMode::Light,
        Some("dark") => ThemeMode::Dark,
        _ => ThemeMode::System,
    };
    if let Some(hue) = root.get_attribute("data-hue").and_then(|h| h.parse().ok()) {
        prefs.set_hue(hue);
    }
    prefs.hue_locked = root.get_attribute("data-hue-lock").as_deref() == Some("1");
    prefs.nav_layout = root
        .get_attribute("data-nav")
        .and_then(|s| NavLayout::parse(&s))
        .unwrap_or_default();
    prefs.rail_collapsed = root.get_attribute("data-rail").as_deref() == Some("collapsed");
    if let Ok(zoom) = root.style().get_property_value("zoom")
        && let Ok(scale) = zoom.parse::<f64>()
    {
        prefs.set_zoom((scale * 100.0).round() as u16);
    }
    prefs
}

fn write_shared_cookie(win: &web_sys::Window, name: &str, val: &str, max_age: u32) {
    let Some(doc) = win.document() else {
        return;
    };
    let Ok(html_doc) = doc.dyn_into::<web_sys::HtmlDocument>() else {
        return;
    };
    let host = win.location().hostname().unwrap_or_default();
    let shared = host == "bresilla.com" || host.ends_with(".bresilla.com");
    let secure = win.location().protocol().ok().as_deref() == Some("https:");
    let mut c = format!("{name}={val}; Path=/; SameSite=Lax");
    if max_age > 0 {
        c.push_str(&format!("; Max-Age={max_age}"));
    }
    if shared {
        c.push_str("; Domain=.bresilla.com");
    }
    if secure {
        c.push_str("; Secure");
    }
    let _ = html_doc.set_cookie(&c);
}

fn apply_and_save_prefs(prefs: &UiPrefs) {
    if let Some(win) = web_sys::window() {
        let theme_str = match prefs.theme {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
            ThemeMode::System => "system",
        };
        let style_str = prefs.style.as_str();
        let density_str = prefs.density.as_str();
        let zoom_f = (prefs.zoom_pct as f64) / 100.0;
        let zoom_str = format!("{zoom_f:.2}");
        let hue_str = prefs.accent_hue.to_string();
        let accent_mode = if prefs.hue_locked { "fixed" } else { "shuffle" };
        let hue_lock_str = if prefs.hue_locked { "1" } else { "0" };
        let nav_str = prefs.nav_layout.as_str();
        let rail_str = if prefs.rail_collapsed {
            "collapsed"
        } else {
            "expanded"
        };
        if let Ok(Some(storage)) = win.local_storage() {
            if let Ok(json) = serde_json::to_string(prefs) {
                let _ = storage.set_item("halo_prefs", &json);
            }
            let _ = storage.set_item("site-theme", theme_str);
            let _ = storage.set_item("site-style", style_str);
            let _ = storage.set_item("site-density", density_str);
            let _ = storage.set_item("accent-hue", &hue_str);
            let _ = storage.set_item("site-accent-mode", accent_mode);
            let _ = storage.set_item("site-zoom", &zoom_str);
            let _ = storage.set_item("site-nav", nav_str);
            let _ = storage.set_item("site-rail", rail_str);
        }
        write_shared_cookie(&win, "bresilla_theme", theme_str, 31_536_000);
        write_shared_cookie(&win, "bresilla_style", style_str, 31_536_000);
        write_shared_cookie(&win, "bresilla_density", density_str, 31_536_000);
        write_shared_cookie(
            &win,
            "bresilla_hue",
            &hue_str,
            if prefs.hue_locked { 31_536_000 } else { 0 },
        );
        write_shared_cookie(&win, "bresilla_accent_mode", accent_mode, 31_536_000);
        write_shared_cookie(&win, "bresilla_zoom", &zoom_str, 31_536_000);
        write_shared_cookie(&win, "bresilla_nav", nav_str, 31_536_000);
        write_shared_cookie(&win, "bresilla_rail", rail_str, 31_536_000);
        if let Some(doc) = win.document()
            && let Some(root) = doc.document_element()
        {
            let _ = root.set_attribute("data-hue", &hue_str);
            let _ = root.set_attribute("data-hue-lock", hue_lock_str);
            let _ = root.set_attribute("data-nav", nav_str);
            if prefs.rail_collapsed {
                let _ = root.set_attribute("data-rail", "collapsed");
            } else {
                let _ = root.remove_attribute("data-rail");
            }
            match prefs.theme {
                ThemeMode::Light => {
                    let _ = root.set_attribute("data-theme", "light");
                }
                ThemeMode::Dark => {
                    let _ = root.set_attribute("data-theme", "dark");
                }
                ThemeMode::System => {
                    let _ = root.remove_attribute("data-theme");
                }
            }
            let _ = root.set_attribute("data-style", style_str);
            let _ = root.set_attribute("data-density", density_str);
            if let Ok(html_el) = root.dyn_into::<web_sys::HtmlElement>() {
                let style = html_el.style();
                let _ =
                    style.set_property("--accent", &format!("hsl({} 65% 50%)", prefs.accent_hue));
                if prefs.zoom_pct == 100 {
                    let _ = style.remove_property("zoom");
                    let _ = style.remove_property("--site-zoom");
                } else {
                    let _ = style.set_property("zoom", &zoom_str);
                    let _ = style.set_property("--site-zoom", &zoom_str);
                }
            }
        }
        if let Ok(ev) = web_sys::Event::new("halo-prefs") {
            let _ = win.dispatch_event(&ev);
        }
    }
}

fn is_editable_target(ev: &web_sys::KeyboardEvent) -> bool {
    let Some(target) = ev.target() else {
        return false;
    };
    let Ok(el) = target.dyn_into::<web_sys::Element>() else {
        return false;
    };
    if el
        .closest("input,textarea,select,[contenteditable='true']")
        .ok()
        .flatten()
        .is_some()
    {
        return true;
    }
    el.get_attribute("contenteditable")
        .is_some_and(|v| v.is_empty() || v == "true")
}

#[component]
fn App() -> Element {
    let app_id = use_hook(detect_app);
    let registry = use_hook(|| std::rc::Rc::new(WebPluginRegistry::with_compiled_defaults()));
    let transport = use_hook(BrowserTransport::new);

    let mut session = use_signal(|| Option::<SessionInfo>::None);
    let mut plugins = use_signal(Vec::<PluginManifest>::new);
    let mut toasts = use_signal(Vec::<ToastItem>::new);
    let mut toast_seq = use_signal(|| 0u64);
    let mut prefs = use_signal(load_prefs);
    let on_prefs_update = Callback::new(move |next: UiPrefs| {
        apply_and_save_prefs(&next);
        prefs.set(next);
    });
    use_context_provider(|| UiPrefsCtx {
        prefs,
        on_change: on_prefs_update,
    });
    let mut shortcuts_open = use_signal(|| false);

    let dynamic_palette = use_signal(Vec::<PaletteItem>::new);
    let plugin_shortcuts = use_signal(Vec::<ShortcutHint>::new);
    use_context_provider(|| DynamicPaletteCtx(dynamic_palette));
    use_context_provider(|| PluginShortcutsCtx(plugin_shortcuts));

    let active_manifest = plugins()
        .into_iter()
        .find(|p| p.id == app_id)
        .or_else(|| registry.get(&app_id).map(|p| p.manifest()));

    let cur_session = session();
    let nav_tabs: Vec<(String, String)> = if let Some(compiled) = registry.get(&app_id) {
        compiled.nav_tabs_for_session(cur_session.as_ref())
    } else if let Some(m) = &active_manifest {
        m.nav
            .iter()
            .map(|n| (n.id.clone(), n.label.clone()))
            .collect()
    } else {
        Vec::new()
    };

    let is_admin = cur_session.as_ref().is_some_and(|s| s.is_admin);
    let create_tabs: Vec<(String, String, String)> = registry
        .get(&app_id)
        .map(|p| p.create_tabs(is_admin))
        .unwrap_or_default();
    let account_tabs: Vec<(String, String)> = registry
        .get(&app_id)
        .map(|p| p.account_tabs(is_admin))
        .unwrap_or_default();

    let default_tab = nav_tabs
        .first()
        .map(|(k, _)| k.clone())
        .unwrap_or_else(|| "overview".to_owned());
    let default_tab_val = default_tab.clone();
    let initial_hash_tab = web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .and_then(|h| h.strip_prefix("#tab=").map(str::to_owned))
        .filter(|s| !s.is_empty());
    let has_hash = initial_hash_tab.is_some();
    let mut active_tab = use_signal(move || initial_hash_tab.unwrap_or(default_tab));
    let mut nav_seq = use_signal(|| 0u64);
    let mut user_picked_tab = use_signal(move || has_hash);
    let mut default_tab_sig = use_signal(move || default_tab_val);

    let mut palette = use_signal(|| PaletteState::for_plugins(&app_id, &[], Vec::new()));

    // Keep plugin-contributed dynamic items synchronized into the command palette.
    use_effect(move || {
        let items = dynamic_palette();
        palette.write().set_dynamic_items(items);
    });

    // Global keyboard bindings: Ctrl/Cmd+K, /, ?, and Escape.
    use_effect(move || {
        let Some(win) = web_sys::window() else {
            return;
        };
        let sync = Closure::<dyn FnMut()>::new(move || {
            let next = load_prefs();
            if *prefs.peek() != next {
                prefs.set(next);
            }
        });
        let _ = win.add_event_listener_with_callback("halo-prefs", sync.as_ref().unchecked_ref());
        sync.forget();
        let closure =
            Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
                if web_sys::window()
                    .and_then(|w| w.document())
                    .is_some_and(|doc| {
                        doc.query_selector("dialog.modal-backdrop[open]")
                            .ok()
                            .flatten()
                            .is_some()
                    })
                    && !shortcuts_open()
                {
                    return;
                }
                if ev.is_composing() || ev.default_prevented() {
                    return;
                }
                let key = ev.key();
                if (ev.ctrl_key() || ev.meta_key()) && key.eq_ignore_ascii_case("k") {
                    ev.prevent_default();
                    shortcuts_open.set(false);
                    palette.write().toggle();
                    return;
                }
                if key == "Escape" {
                    if palette().open {
                        palette.write().close();
                    } else if shortcuts_open() {
                        shortcuts_open.set(false);
                    }
                    return;
                }
                if ev.ctrl_key() || ev.meta_key() || ev.alt_key() || is_editable_target(&ev) {
                    return;
                }
                if key == "/" && !palette().open {
                    ev.prevent_default();
                    shortcuts_open.set(false);
                    palette.write().open_palette();
                } else if key == "?" && !palette().open {
                    ev.prevent_default();
                    shortcuts_open.set(!shortcuts_open());
                }
            });
        let _ = win.add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());
        closure.forget();

        let sync_tab_from_url = move || {
            let Some(win) = web_sys::window() else {
                return;
            };
            let pathname = win.location().pathname().unwrap_or_else(|_| "/".to_owned());
            if pathname != "/" && !pathname.is_empty() {
                return;
            }
            let hash = win.location().hash().unwrap_or_default();
            let target_tab = if let Some(t) = hash.strip_prefix("#tab=").filter(|s| !s.is_empty()) {
                t.to_owned()
            } else if hash.is_empty() {
                default_tab_sig
                    .try_peek()
                    .map(|v| v.clone())
                    .unwrap_or_default()
            } else {
                return;
            };
            let cur = active_tab.try_peek().map(|v| v.clone()).unwrap_or_default();
            if !target_tab.is_empty() && target_tab != cur {
                user_picked_tab.set(true);
                active_tab.set(target_tab);
                let next_seq = nav_seq.try_peek().map(|v| *v).unwrap_or(0) + 1;
                nav_seq.set(next_seq);
            }
        };
        let hash_cb = Closure::<dyn FnMut()>::new(sync_tab_from_url);
        let _ =
            win.add_event_listener_with_callback("hashchange", hash_cb.as_ref().unchecked_ref());
        let _ = win.add_event_listener_with_callback("popstate", hash_cb.as_ref().unchecked_ref());
        hash_cb.forget();
    });

    // Fetch session & plugin manifests on mount.
    let t_boot = transport.clone();
    let app_boot = app_id.clone();
    let reg_boot = registry.clone();
    let mut booted = use_signal(|| false);
    use_effect(move || {
        if !booted() {
            booted.set(true);
            let client = t_boot.clone();
            let active_id = app_boot.clone();
            let reg = reg_boot.clone();
            spawn(async move {
                let (sess_res, plugins_res) =
                    futures_util::future::join(client.session(), client.list_plugins()).await;
                let mut cur_sess = None;
                if let Ok(info) = sess_res {
                    client.set_csrf(info.csrf_token.clone());
                    if let Some(compiled) = reg.get(&active_id)
                        && let Some((first_id, _)) = compiled
                            .nav_tabs_for_session(Some(&info))
                            .into_iter()
                            .next()
                    {
                        default_tab_sig.set(first_id.clone());
                        if !user_picked_tab() {
                            active_tab.set(first_id);
                        }
                    }
                    cur_sess = Some(info.clone());
                    session.set(Some(info));
                }
                if let Ok(resp) = plugins_res {
                    let mut list = resp.plugins;
                    let visible_tabs: Vec<(String, String)> =
                        if let Some(compiled) = reg.get(&active_id) {
                            compiled.nav_tabs_for_session(cur_sess.as_ref())
                        } else {
                            list.iter()
                                .find(|p| p.id == active_id)
                                .map(|m| {
                                    m.nav
                                        .iter()
                                        .map(|n| (n.id.clone(), n.label.clone()))
                                        .collect()
                                })
                                .unwrap_or_default()
                        };
                    let mut app_meta = list.iter_mut().find(|p| p.id == active_id);
                    if let (Some(plugin), Some(meta)) =
                        (reg.get(&active_id), app_meta.as_deref_mut())
                    {
                        let signed_in = cur_sess
                            .as_ref()
                            .and_then(|s| s.identity.user.as_deref())
                            .is_some_and(|u| !u.is_empty());
                        let is_adm = cur_sess.as_ref().is_some_and(|s| s.is_admin);
                        let account = plugin.account_tabs(is_adm);
                        let create = plugin.create_tabs(is_adm);
                        meta.commands.retain(|cmd| {
                            let Some(tab) = cmd.target.strip_prefix("tab:") else {
                                return true;
                            };
                            if create.iter().any(|(id, _, _)| id == tab) {
                                return signed_in;
                            }
                            let section = plugin.nav_section(tab);
                            visible_tabs
                                .iter()
                                .any(|(id, _)| id == tab || id == section)
                                || (signed_in && account.iter().any(|(id, _)| id == tab))
                        });
                    }
                    let app_icon = app_meta
                        .map(|m| m.icon.clone())
                        .unwrap_or_else(|| "box".to_owned());
                    let tab_items: Vec<PaletteItem> = visible_tabs
                        .into_iter()
                        .map(|(id, label)| PaletteItem {
                            id: format!("tab:{id}"),
                            label,
                            description: String::new(),
                            icon: app_icon.clone(),
                            kind: PaletteKind::Route,
                            target: format!("tab:{id}"),
                            is_current: false,
                        })
                        .collect();
                    let mut next_pal = PaletteState::for_plugins(&active_id, &list, tab_items);
                    next_pal.set_dynamic_items(dynamic_palette());
                    palette.set(next_pal);
                    plugins.set(list);
                }
            });
        }
    });

    let header_title = active_manifest
        .as_ref()
        .map(|m| m.title.clone())
        .unwrap_or_else(|| app_id.clone());
    let header_icon = active_manifest
        .as_ref()
        .map(|m| m.icon.clone())
        .unwrap_or_else(|| "box".to_owned());

    // Keep document.title synchronized with active tab & app title.
    {
        let title_now = header_title.clone();
        let tab_now = active_tab();
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            doc.set_title(&format!("{tab_now} · {title_now}"));
        }
    }

    let on_flash = EventHandler::new(move |f: Flash| {
        let id = toast_seq() + 1;
        toast_seq.set(id);
        let toast = ToastItem { id, flash: f };
        let timeout = toast.timeout_ms();
        {
            let mut list = toasts.write();
            list.push(toast);
            while list.len() > 4 {
                list.remove(0);
            }
        }
        if let (Some(ms), Some(win)) = (timeout, web_sys::window()) {
            let cb = Closure::once_into_js(move || {
                toasts.write().retain(|t| t.id != id);
            });
            let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                ms,
            );
        }
    });

    let host_manifest = active_manifest
        .clone()
        .unwrap_or_else(|| PluginManifest::compiled(&app_id, &app_id, "", "box"));
    let on_sync_section = use_callback(move |t: String| {
        user_picked_tab.set(true);
        if *active_tab.peek() != t {
            active_tab.set(t);
        }
    });
    let on_section = use_callback(move |t: String| {
        user_picked_tab.set(true);
        if let Some(win) = web_sys::window() {
            let target_url = if t == *default_tab_sig.peek() {
                "/".to_owned()
            } else {
                format!("/#tab={t}")
            };
            let cur_path = win.location().pathname().unwrap_or_else(|_| "/".to_owned());
            let cur_hash = win.location().hash().unwrap_or_default();
            let cur_full = format!("{cur_path}{cur_hash}");
            let already_on_canonical = cur_hash.is_empty() && cur_path == format!("/{t}");
            if cur_full != target_url
                && !already_on_canonical
                && let Ok(hist) = win.history()
            {
                let _ =
                    hist.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&target_url));
            }
        }
        active_tab.set(t);
    });
    let web_host = WebHost {
        transport: transport.clone(),
        session: session(),
        active_tab: active_tab(),
        on_section,
        on_sync_section,
        nav_seq: nav_seq(),
        manifest: host_manifest,
    };

    let navigate_tab = move |t: String| {
        on_section.call(t);
        nav_seq.set(nav_seq() + 1);
    };

    let on_palette_action = move |act: String| match act.as_str() {
        "style:pixel" | "style:halo" => {
            let mut next = prefs();
            next.style = StylePreset::Pixel;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "style:tsugumori" => {
            let mut next = prefs();
            next.style = StylePreset::Tsugumori;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "style:material" => {
            let mut next = prefs();
            next.style = StylePreset::Material;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "theme:dark" => {
            let mut next = prefs();
            next.theme = ThemeMode::Dark;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "theme:light" => {
            let mut next = prefs();
            next.theme = ThemeMode::Light;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "theme:system" => {
            let mut next = prefs();
            next.theme = ThemeMode::System;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "density:loose" => {
            let mut next = prefs();
            next.density = DensityMode::Loose;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "density:normal" => {
            let mut next = prefs();
            next.density = DensityMode::Normal;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "density:dense" => {
            let mut next = prefs();
            next.density = DensityMode::Dense;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "zoom:in" => {
            let mut next = prefs();
            next.zoom_in();
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "zoom:out" => {
            let mut next = prefs();
            next.zoom_out();
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "zoom:reset" => {
            let mut next = prefs();
            next.reset_zoom();
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "accent:random" => {
            let mut next = prefs();
            next.hue_locked = false;
            next.set_hue(next.accent_hue.wrapping_add(73));
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "nav:top" => {
            let mut next = prefs();
            next.nav_layout = NavLayout::Top;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "nav:side" => {
            let mut next = prefs();
            next.nav_layout = NavLayout::Side;
            apply_and_save_prefs(&next);
            prefs.set(next);
        }
        "shortcuts" => shortcuts_open.set(true),
        _ => {}
    };

    let current_tab = active_tab();
    let active_section = registry
        .get(&app_id)
        .map_or(current_tab.as_str(), |plugin| {
            plugin.nav_section(&current_tab)
        })
        .to_owned();
    let nav_icons: Vec<(String, String)> = active_manifest
        .as_ref()
        .map(|m| {
            m.commands
                .iter()
                .filter_map(|c| {
                    c.target
                        .strip_prefix("tab:")
                        .map(|t| (t.to_owned(), c.icon.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    let nav_layout = prefs().nav_layout;
    let rail_collapsed = prefs().rail_collapsed;
    let on_toggle_rail = move |_| {
        let mut next = prefs.peek().clone();
        next.rail_collapsed = !next.rail_collapsed;
        apply_and_save_prefs(&next);
        prefs.set(next);
    };
    rsx! {
        Header {
            title: header_title,
            icon: header_icon,
            session: session(),
            nav_tabs: nav_tabs,
            nav_icons: nav_icons,
            create_tabs: create_tabs,
            account_tabs: account_tabs,
            active_tab: current_tab.clone(),
            active_section,
            nav_layout,
            rail_collapsed,
            on_toggle_rail,
            on_tab: navigate_tab,
            on_open_services: move |_| palette.write().open_services(),
            on_open_palette: move |_| palette.write().open_palette(),
        }
        CommandPalette {
            palette: palette,
            current_tab,
            on_close: move |_| palette.write().close(),
            on_navigate_tab: navigate_tab,
            on_action: on_palette_action,
        }
        ShortcutsModal {
            open: shortcuts_open(),
            plugin_shortcuts: plugin_shortcuts(),
            on_close: move |_| shortcuts_open.set(false),
        }
        ToastStack {
            toasts: toasts(),
            on_dismiss: move |id: u64| toasts.write().retain(|t| t.id != id),
        }
        div { class: "site-stage",
            main {
                "data-view": nav_seq() % 2,
                if let Some(plugin) = registry.get(&app_id) {
                    {plugin.render(web_host, on_flash)}
                } else if active_manifest.is_some() {
                    ExternalPluginView { host: web_host, on_flash: on_flash }
                } else {
                    div { class: "card",
                        h2 { "Plugin \"{app_id}\" is not loaded" }
                        p { class: "mute", "Enable its Cargo plugin feature or attach it as an external plugin (--plugin / HALO_PLUGINS_DIR)." }
                    }
                }
            }
        }
    }
}

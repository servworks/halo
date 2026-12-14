//! Generic Dioxus WASM SPA entrypoint dispatching dynamically to compiled or external Halo plugins.

mod external;
mod registry;

use dioxus::prelude::*;
use external::ExternalPluginView;
use halo_core::{HaloTransportExt, PaletteItem, PaletteKind, PaletteState, ThemeMode, UiPrefs};
use halo_plugin::{
    kit::{CommandPalette, FlashBanner, Header},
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
    let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
        return UiPrefs::default();
    };
    storage
        .get_item("halo_prefs")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<UiPrefs>(&raw).ok())
        .unwrap_or_default()
}

fn apply_and_save_prefs(prefs: &UiPrefs) {
    if let Some(win) = web_sys::window() {
        if let Ok(Some(storage)) = win.local_storage()
            && let Ok(json) = serde_json::to_string(prefs)
        {
            let _ = storage.set_item("halo_prefs", &json);
        }
        if let Some(doc) = win.document()
            && let Some(root) = doc.document_element()
        {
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
            if let Ok(html_el) = root.dyn_into::<web_sys::HtmlElement>() {
                let style = html_el.style();
                let _ =
                    style.set_property("--accent", &format!("hsl({} 65% 50%)", prefs.accent_hue));
                let _ = style.set_property("font-size", &format!("{}%", prefs.zoom_pct));
            }
        }
    }
}

#[component]
fn App() -> Element {
    let app_id = use_hook(detect_app);
    let registry = use_hook(|| std::rc::Rc::new(WebPluginRegistry::with_compiled_defaults()));
    let transport = use_hook(BrowserTransport::new);

    let mut session = use_signal(|| Option::<SessionInfo>::None);
    let mut plugins = use_signal(Vec::<PluginManifest>::new);
    let mut flash = use_signal(|| Option::<Flash>::None);
    let mut prefs = use_signal(load_prefs);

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
        .map(|p| p.create_tabs())
        .unwrap_or_default();
    let account_tabs: Vec<(String, String)> = registry
        .get(&app_id)
        .map(|p| p.account_tabs(is_admin))
        .unwrap_or_default();

    let default_tab = nav_tabs
        .first()
        .map(|(k, _)| k.clone())
        .unwrap_or_else(|| "overview".to_owned());
    let initial_hash_tab = web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .and_then(|h| h.strip_prefix("#tab=").map(str::to_owned))
        .filter(|s| !s.is_empty());
    let has_hash = initial_hash_tab.is_some();
    let mut active_tab = use_signal(move || initial_hash_tab.unwrap_or(default_tab));
    let mut nav_seq = use_signal(|| 0u64);
    let mut user_picked_tab = use_signal(move || has_hash);

    let mut palette = use_signal(|| PaletteState::for_plugins(&app_id, &[], Vec::new()));

    // Global Ctrl+K / Cmd+K & Escape shortcut handler
    use_effect(move || {
        let Some(win) = web_sys::window() else {
            return;
        };
        let closure =
            Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
                let key = ev.key();
                if (ev.ctrl_key() || ev.meta_key()) && key.eq_ignore_ascii_case("k") {
                    ev.prevent_default();
                    palette.write().toggle();
                } else if key == "Escape" && palette().open {
                    palette.write().close();
                }
            });
        let _ = win.add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());
        closure.forget();
    });

    // Fetch session & plugin manifests on mount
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
                if let Ok(info) = client.session().await {
                    client.set_csrf(info.csrf_token.clone());
                    if !user_picked_tab()
                        && let Some(compiled) = reg.get(&active_id)
                        && let Some((first_id, _)) = compiled
                            .nav_tabs_for_session(Some(&info))
                            .into_iter()
                            .next()
                    {
                        active_tab.set(first_id);
                    }
                    session.set(Some(info));
                }
                if let Ok(resp) = client.list_plugins().await {
                    let list = resp.plugins;
                    let tab_items: Vec<PaletteItem> = list
                        .iter()
                        .find(|p| p.id == active_id)
                        .map(|m| {
                            m.nav
                                .iter()
                                .map(|n| PaletteItem {
                                    id: format!("tab:{}", n.id),
                                    label: n.label.clone(),
                                    description: format!("{} tab", m.title),
                                    icon: m.icon.clone(),
                                    kind: PaletteKind::Route,
                                    target: format!("tab:{}", n.id),
                                    is_current: false,
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    palette.set(PaletteState::for_plugins(&active_id, &list, tab_items));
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

    // Keep document.title synchronized with active tab & app title
    {
        let title_now = header_title.clone();
        let tab_now = active_tab();
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            doc.set_title(&format!("{tab_now} · {title_now}"));
        }
    }

    let on_flash = EventHandler::new(move |f: Flash| flash.set(Some(f)));

    let host_manifest = active_manifest
        .clone()
        .unwrap_or_else(|| PluginManifest::compiled(&app_id, &app_id, "", "box"));
    let web_host = WebHost {
        transport: transport.clone(),
        session: session(),
        active_tab: active_tab(),
        nav_seq: nav_seq(),
        manifest: host_manifest,
    };

    let navigate_tab = move |t: String| {
        user_picked_tab.set(true);
        if let Some(win) = web_sys::window() {
            let _ = win.location().set_hash(&format!("tab={t}"));
        }
        active_tab.set(t);
        nav_seq.set(nav_seq() + 1);
    };

    rsx! {
        Header {
            title: header_title,
            icon: header_icon,
            session: session(),
            nav_tabs: nav_tabs,
            create_tabs: create_tabs,
            account_tabs: account_tabs,
            active_tab: active_tab(),
            on_tab: navigate_tab,
            on_open_palette: move |_| palette.write().open_palette(),
            prefs: prefs,
            on_prefs_change: move |next: UiPrefs| {
                apply_and_save_prefs(&next);
                prefs.set(next);
            }
        }
        CommandPalette {
            palette: palette,
            on_close: move |_| palette.write().close(),
            on_navigate_tab: navigate_tab,
        }
        main {
            FlashBanner {
                flash: flash(),
                on_dismiss: move |_| flash.set(None),
            }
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

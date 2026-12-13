//! `halo-web` Dioxus 0.7 WASM SPA entrypoint mounting the active app from `<meta name="halo-app">`.

mod api;
mod apps;
mod kit;

use api::BrowserHaloApi;
use apps::{
    bank::BankView, cast::CastView, gate::GateView, info::InfoView, nav_tabs_for, silo::SiloView,
    veco::VecoView, warp::WarpView,
};
use dioxus::prelude::*;
use halo_core::{HaloApi, PaletteItem, PaletteKind, PaletteState, ThemeMode, UiPrefs};
use halo_protocol::{AppKind, Flash, SessionInfo};
use kit::{CommandPalette, FlashBanner, Header};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

fn detect_app_kind() -> AppKind {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector(r#"meta[name="halo-app"]"#).ok().flatten())
        .and_then(|el| el.get_attribute("content"))
        .and_then(|s| s.parse::<AppKind>().ok())
        .unwrap_or(AppKind::Info)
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

fn apply_prefs(prefs: &UiPrefs) {
    let Some(win) = web_sys::window() else {
        return;
    };
    if let Ok(Some(storage)) = win.local_storage()
        && let Ok(json) = serde_json::to_string(prefs)
    {
        let _ = storage.set_item("halo_prefs", &json);
    }
    if let Some(root) = win.document().and_then(|d| d.document_element()) {
        match prefs.theme {
            ThemeMode::System => {
                let _ = root.remove_attribute("data-theme");
            }
            ThemeMode::Light => {
                let _ = root.set_attribute("data-theme", "light");
            }
            ThemeMode::Dark => {
                let _ = root.set_attribute("data-theme", "dark");
            }
        }
        if let Some(html_el) = root.dyn_ref::<web_sys::HtmlElement>() {
            let _ = html_el
                .style()
                .set_property("--site-accent-hue", &prefs.accent_hue.to_string());
            let _ = html_el
                .style()
                .set_property("zoom", &format!("{}%", prefs.zoom_pct));
        }
    }
}

#[component]
fn App() -> Element {
    let app = detect_app_kind();
    let api = use_hook(BrowserHaloApi::new);
    let nav_tabs = nav_tabs_for(app);
    let default_tab = nav_tabs
        .first()
        .map(|(k, _)| k.clone())
        .unwrap_or_else(|| "overview".to_owned());

    let mut active_tab = use_signal(move || default_tab);
    let mut session = use_signal(|| None::<SessionInfo>);
    let mut flash = use_signal(|| None::<Flash>);
    let mut prefs = use_signal(load_prefs);
    let mut palette = use_signal(move || {
        let extra = nav_tabs_for(app)
            .into_iter()
            .map(|(k, label)| PaletteItem {
                id: format!("tab:{k}"),
                label,
                description: format!("{} section", app.title()),
                icon: app.default_icon().to_owned(),
                kind: PaletteKind::Route,
                target: format!("tab:{k}"),
                is_current: false,
            })
            .collect();
        PaletteState::for_app(app, extra)
    });

    let api_sess = api.clone();
    use_effect(move || {
        apply_prefs(&prefs());
        let client = api_sess.clone();
        spawn(async move {
            if let Ok(s) = client.session().await {
                session.set(Some(s));
            }
        });
        if let Some(win) = web_sys::window() {
            let mut pal = palette;
            let on_key = Closure::wrap(Box::new(move |e: web_sys::KeyboardEvent| {
                if (e.ctrl_key() || e.meta_key()) && e.key().eq_ignore_ascii_case("k") {
                    e.prevent_default();
                    pal.write().toggle();
                } else if e.key() == "Escape" && pal.read().open {
                    pal.write().close();
                }
            }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
            let _ =
                win.add_event_listener_with_callback("keydown", on_key.as_ref().unchecked_ref());
            on_key.forget();
        }
    });

    let on_flash = EventHandler::new(move |f: Flash| {
        flash.set(Some(f));
    });

    rsx! {
        Header {
            app,
            session: session(),
            nav_tabs,
            active_tab: active_tab(),
            on_tab: move |t| active_tab.set(t),
            on_open_palette: move |_| palette.write().open_palette(),
            prefs,
            on_prefs_change: move |next: UiPrefs| {
                apply_prefs(&next);
                prefs.set(next);
            },
        }
        CommandPalette {
            palette,
            on_close: move |_| palette.write().close(),
            on_navigate_tab: move |t| active_tab.set(t),
        }
        main {
            FlashBanner {
                flash: flash(),
                on_dismiss: move |_| flash.set(None),
            }
            match app {
                AppKind::Info => rsx! { InfoView { api: api.clone(), active_tab: active_tab(), on_flash } },
                AppKind::Silo => rsx! { SiloView { api: api.clone(), active_tab: active_tab(), on_flash } },
                AppKind::Bank => rsx! { BankView { api: api.clone(), active_tab: active_tab(), on_flash } },
                AppKind::Cast => rsx! { CastView { api: api.clone(), active_tab: active_tab(), on_flash } },
                AppKind::Warp => rsx! { WarpView { api: api.clone(), active_tab: active_tab(), on_flash } },
                AppKind::Gate => rsx! { GateView { api: api.clone(), active_tab: active_tab(), on_flash } },
                AppKind::Veco => rsx! { VecoView { api: api.clone(), active_tab: active_tab(), on_flash } },
            }
        }
    }
}

fn main() {
    #[cfg(target_arch = "wasm32")]
    dioxus::launch(App);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = App;
    }
}

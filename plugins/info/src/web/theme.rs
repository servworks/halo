//! Global appearance settings (`info.bresilla.com` → applies across all `*.bresilla.com` sites).

use dioxus::prelude::*;
use halo_core::{StylePreset, ThemeMode, UiPrefs};
use halo_plugin::kit::{Badge, Icon, PageBand, UiPrefsCtx};
use halo_protocol::{Flash, StatusTone};

const HUE_SWATCHES: &[(&str, u16)] = &[
    ("Steel Blue", 210),
    ("Emerald", 145),
    ("Cyan", 185),
    ("Violet", 265),
    ("Amber", 38),
    ("Rose", 345),
    ("Crimson", 4),
];

#[component]
pub fn ThemeView(on_flash: EventHandler<Flash>) -> Element {
    let ctx = try_consume_context::<UiPrefsCtx>();
    let cur: UiPrefs = ctx.map(|c| (c.prefs)()).unwrap_or_default();

    let update = move |mutate: fn(&mut UiPrefs)| {
        if let Some(c) = ctx {
            let mut next = c.prefs.peek().clone();
            mutate(&mut next);
            c.on_change.call(next);
        }
    };

    let set_style = move |preset: StylePreset| {
        if let Some(c) = ctx {
            let mut next = c.prefs.peek().clone();
            next.style = preset;
            c.on_change.call(next);
            on_flash.call(Flash::success(format!(
                "Style set to {} across all *.bresilla.com sites",
                preset.label()
            )));
        }
    };

    let set_theme = move |mode: ThemeMode| {
        if let Some(c) = ctx {
            let mut next = c.prefs.peek().clone();
            next.theme = mode;
            c.on_change.call(next);
        }
    };

    let set_hue = move |hue: u16, lock: bool| {
        if let Some(c) = ctx {
            let mut next = c.prefs.peek().clone();
            next.set_hue(hue);
            next.hue_locked = lock;
            c.on_change.call(next);
        }
    };

    let style_cards = [
        (
            StylePreset::Halo,
            "sw-halo",
            "Clean utilitarian Servworks design with balanced borders, subtle accent tints, and crisp monospace density.",
        ),
        (
            StylePreset::Tsugumori,
            "sw-tsugumori",
            "Eva tactical HUD aesthetic — 0px square geometry, 4-corner L-brackets, diagonal hatching, dot grid, and glitch/glint motion.",
        ),
        (
            StylePreset::Material,
            "sw-material",
            "Eva Material 3 Expressive — tonal elevated surfaces, soft rounded cards, full-pill controls, and spring press deformation.",
        ),
    ];

    rsx! {
        PageBand {
            title: "Appearance".to_owned(),
            icon: "palette".to_owned(),
            summary: Some(rsx! {
                span { class: "pill", "Synced across *.bresilla.com" }
            }),
        }

        section { class: "set",
            h3 {
                "Style"
                span { class: "note", "applies globally across veco, cast, bank, silo, warp, gate, and info" }
            }
            div {
                div { class: "theme-grid",
                    for (preset, sw_cls, desc) in style_cards {
                        {
                            let active = cur.style == preset;
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: if active { "theme-card on" } else { "theme-card" },
                                    onclick: move |_| set_style(preset),
                                    div { class: "theme-card-head",
                                        b { "{preset.label()}" }
                                        if active {
                                            Badge { label: "active".to_owned(), tone: StatusTone::Ok }
                                        }
                                    }
                                    div { class: "theme-swatch-row {sw_cls}",
                                        i { class: "sw-bar" }
                                        i {}
                                        i {}
                                    }
                                    div { class: "theme-card-desc", "{desc}" }
                                }
                            }
                        }
                    }
                }
            }
        }

        section { class: "set",
            h3 {
                "Color Mode & Accent"
                span { class: "note", "orthogonal to style preset" }
            }
            div {
                div { class: "fields",
                    label { "Color mode" }
                    div { class: "row",
                        span { class: "seg",
                            for (mode, lbl) in [(ThemeMode::System, "Auto"), (ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")] {
                                {
                                    let active = cur.theme == mode;
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if active { "on" } else { "" },
                                            onclick: move |_| set_theme(mode),
                                            "{lbl}"
                                        }
                                    }
                                }
                            }
                        }
                    }

                    label { "Accent hue" }
                    div { class: "row",
                        div { class: "hue-swatches",
                            for (name, hue) in HUE_SWATCHES {
                                {
                                    let h = *hue;
                                    let active = cur.hue_locked && cur.accent_hue == h;
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if active { "hue-swatch on" } else { "hue-swatch" },
                                            title: "{name} ({h}°)",
                                            style: "background: hsl({h} 65% 50%);",
                                            onclick: move |_| set_hue(h, true),
                                        }
                                    }
                                }
                            }
                        }
                        input {
                            r#type: "range",
                            class: "hue-slider",
                            min: "0",
                            max: "359",
                            value: "{cur.accent_hue}",
                            oninput: move |e| {
                                if let Ok(v) = e.value().parse::<u16>() {
                                    set_hue(v, true);
                                }
                            },
                        }
                        span { class: "pill", "{cur.accent_hue}°" }
                        button {
                            r#type: "button",
                            class: if !cur.hue_locked { "fpill on" } else { "fpill" },
                            onclick: move |_| {
                                let next_h = cur.accent_hue.wrapping_add(53) % 360;
                                set_hue(next_h, false);
                            },
                            "Random on reload"
                        }
                    }

                    label { "Interface zoom" }
                    div { class: "row",
                        span { class: "seg",
                            button {
                                r#type: "button",
                                onclick: move |_| update(|p| p.zoom_out()),
                                "−"
                            }
                            button {
                                r#type: "button",
                                onclick: move |_| update(|p| p.reset_zoom()),
                                "{cur.zoom_pct}%"
                            }
                            button {
                                r#type: "button",
                                onclick: move |_| update(|p| p.zoom_in()),
                                "+"
                            }
                        }
                    }
                }
            }
        }

        section { class: "set",
            h3 {
                "Live Preview"
                span { class: "note", "{cur.style.label()} · {cur.theme.as_str()} · {cur.accent_hue}°" }
            }
            div {
                div { class: "theme-preview-bar",
                    button { r#type: "button", class: "btn primary",
                        Icon { name: "palette".to_owned(), size: 14 }
                        span { "Primary" }
                    }
                    button { r#type: "button", class: "btn", "Secondary" }
                    button { r#type: "button", class: "btn ghost", "Ghost" }
                    button { r#type: "button", class: "danger small", "Danger" }
                    button { r#type: "button", class: "fpill on", "Filter Active" }
                    button { r#type: "button", class: "fpill", "Filter Idle" }
                    Badge { label: "ok".to_owned(), tone: StatusTone::Ok }
                    Badge { label: "warn".to_owned(), tone: StatusTone::Warn }
                    Badge { label: "fail".to_owned(), tone: StatusTone::Fail }
                    span { class: "bar", i { style: "width: 68%;" } }
                }
            }
        }
    }
}

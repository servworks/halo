//! Global appearance settings (`info.bresilla.com` → applies across all `*.bresilla.com` sites).

use dioxus::prelude::*;
use halo_core::{DensityMode, NavLayout, StylePreset, ThemeMode, UiPrefs};
use halo_plugin::kit::{Badge, Icon, PageBand, UiPrefsCtx};
use halo_protocol::StatusTone;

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
pub fn ThemeView() -> Element {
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
        }
    };

    let set_theme = move |mode: ThemeMode| {
        if let Some(c) = ctx {
            let mut next = c.prefs.peek().clone();
            next.theme = mode;
            c.on_change.call(next);
        }
    };

    let set_density = move |density: DensityMode| {
        if let Some(c) = ctx {
            let mut next = c.prefs.peek().clone();
            next.density = density;
            c.on_change.call(next);
        }
    };

    let set_nav = move |layout: NavLayout| {
        if let Some(c) = ctx {
            let mut next = c.prefs.peek().clone();
            next.nav_layout = layout;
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
            StylePreset::Pixel,
            "sw-pixel",
            "Flat controls, pixel type and mosaic motion",
        ),
        (
            StylePreset::Tsugumori,
            "sw-tsugumori",
            "Instrument panels and precise markings",
        ),
        (
            StylePreset::Material,
            "sw-material",
            "Material You colors and fluid shapes",
        ),
    ];

    rsx! {
        PageBand {
            title: "Appearance".to_owned(),
            icon: "palette".to_owned(),
            summary: Some(rsx! {
                span { class: "pill", "Shared across all sites" }
            }),
        }

        section { class: "set",
            h3 {
                "Style"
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
                                    aria_pressed: "{active}",
                                    aria_label: "{preset.label()}",
                                    onclick: move |_| set_style(preset),
                                    span { class: "theme-sample {sw_cls}", aria_hidden: "true",
                                        span { class: "sample-nav",
                                            Icon { name: "overview".to_owned(), size: 15 }
                                            "Overview"
                                        }
                                        span { class: "sample-panel",
                                            Icon { name: "cpu".to_owned(), size: 20 }
                                            span { "CPU" }
                                            b { "68%" }
                                            i {}
                                        }
                                    }
                                    div { class: "theme-card-head",
                                        b { "{preset.label()}" }
                                        if active { Icon { name: "check".to_owned(), size: 18 } }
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
                "Display"
            }
            div {
                div { class: "fields theme-fields",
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
                                            aria_pressed: "{active}",
                                            onclick: move |_| set_theme(mode),
                                            "{lbl}"
                                        }
                                    }
                                }
                            }
                        }
                    }

                    label { "Density" }
                    div { class: "row",
                        span { class: "seg",
                            for density in [DensityMode::Loose, DensityMode::Normal, DensityMode::Dense] {
                                {
                                    let active = cur.density == density;
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if active { "on" } else { "" },
                                            aria_pressed: "{active}",
                                            onclick: move |_| set_density(density),
                                            "{density.label()}"
                                        }
                                    }
                                }
                            }
                        }
                    }

                    label { "Navigation" }
                    div { class: "row",
                        span { class: "seg",
                            for (layout, lbl) in [(NavLayout::Top, "Top bar"), (NavLayout::Side, "Left sidebar")] {
                                {
                                    let active = cur.nav_layout == layout;
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if active { "on" } else { "" },
                                            aria_pressed: "{active}",
                                            onclick: move |_| set_nav(layout),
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
                                    let active = cur.accent_hue == h;
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: if active { "hue-swatch on" } else { "hue-swatch" },
                                            title: "{name} ({h}°)",
                                            aria_label: "{name}",
                                            aria_pressed: "{active}",
                                            style: "background: hsl({h} 65% 50%);",
                                            onclick: move |_| set_hue(h, cur.hue_locked),
                                        }
                                    }
                                }
                            }
                        }
                        input {
                            r#type: "range",
                            class: "hue-slider",
                            aria_label: "Accent hue",
                            min: "0",
                            max: "359",
                            style: "--level: {f32::from(cur.accent_hue) / 3.59}%;",
                            value: "{cur.accent_hue}",
                            oninput: move |e| {
                                if let Ok(v) = e.value().parse::<u16>() {
                                    set_hue(v, cur.hue_locked);
                                }
                            },
                        }
                        span { class: "pill", "{cur.accent_hue}°" }
                        span { class: "seg", role: "group", aria_label: "Accent behavior for all styles",
                            button {
                                r#type: "button",
                                class: if !cur.hue_locked { "on" } else { "" },
                                aria_pressed: "{!cur.hue_locked}",
                                onclick: move |_| set_hue((cur.accent_hue + 137) % 360, false),
                                "Random on reload"
                            }
                            button {
                                r#type: "button",
                                class: if cur.hue_locked { "on" } else { "" },
                                aria_pressed: "{cur.hue_locked}",
                                onclick: move |_| set_hue(cur.accent_hue, true),
                                "Fixed"
                            }
                        }
                    }

                    label { "Interface zoom" }
                    div { class: "row",
                        span { class: "seg",
                            button {
                                r#type: "button",
                                aria_label: "Zoom out",
                                disabled: cur.zoom_pct <= 70,
                                onclick: move |_| update(|p| p.zoom_out()),
                                "−"
                            }
                            button {
                                r#type: "button",
                                aria_label: "Reset zoom",
                                onclick: move |_| update(|p| p.reset_zoom()),
                                "{cur.zoom_pct}%"
                            }
                            button {
                                r#type: "button",
                                aria_label: "Zoom in",
                                disabled: cur.zoom_pct >= 200,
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
                "Preview"
                span { class: "note", "{cur.style.label()} · {cur.theme.as_str()} · {cur.density.as_str()} · {cur.accent_hue}°" }
            }
            div {
                div { class: "theme-preview-bar",
                    button { r#type: "button", class: "btn primary",
                        Icon { name: "palette".to_owned(), size: 14 }
                        span { "Primary" }
                    }
                    button { r#type: "button", class: "btn", "Secondary" }
                    button { r#type: "button", class: "btn ghost", "Ghost" }
                    button { r#type: "button", class: "btn danger", "Danger" }
                    button { r#type: "button", class: "fpill on", "Selected" }
                    button { r#type: "button", class: "fpill", "Filter" }
                    Badge { label: "ok".to_owned(), tone: StatusTone::Ok }
                    Badge { label: "warn".to_owned(), tone: StatusTone::Warn }
                    Badge { label: "fail".to_owned(), tone: StatusTone::Fail }
                    span { class: "bar", i { style: "width: 68%;" } }
                }
            }
        }
    }
}

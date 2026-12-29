//! Renderer-agnostic user UI preferences (theme, accent hue, zoom).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub const fn cycle(self) -> Self {
        match self {
            Self::System => Self::Dark,
            Self::Dark => Self::Light,
            Self::Light => Self::System,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StylePreset {
    #[default]
    #[serde(alias = "halo", alias = "minimal")]
    Pixel,
    Tsugumori,
    Material,
}

impl StylePreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pixel => "pixel",
            Self::Tsugumori => "tsugumori",
            Self::Material => "material",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pixel => "Pixel",
            Self::Tsugumori => "Tsugumori",
            Self::Material => "Material",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pixel" | "halo" | "minimal" => Some(Self::Pixel),
            "tsugumori" | "tsugimori" => Some(Self::Tsugumori),
            "material" => Some(Self::Material),
            _ => None,
        }
    }

    pub const fn cycle(self) -> Self {
        match self {
            Self::Pixel => Self::Tsugumori,
            Self::Tsugumori => Self::Material,
            Self::Material => Self::Pixel,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NavLayout {
    #[default]
    Top,
    Side,
}

impl NavLayout {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Side => "side",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "top" => Some(Self::Top),
            "side" | "left" | "rail" => Some(Self::Side),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DensityMode {
    Loose,
    #[default]
    Normal,
    Dense,
}

impl DensityMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Loose => "loose",
            Self::Normal => "normal",
            Self::Dense => "dense",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Loose => "Loose",
            Self::Normal => "Normal",
            Self::Dense => "Dense",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "loose" | "comfortable" | "spacious" => Some(Self::Loose),
            "normal" | "default" | "medium" => Some(Self::Normal),
            "dense" | "compact" | "tight" => Some(Self::Dense),
            _ => None,
        }
    }

    pub const fn cycle(self) -> Self {
        match self {
            Self::Loose => Self::Normal,
            Self::Normal => Self::Dense,
            Self::Dense => Self::Loose,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPrefs {
    pub theme: ThemeMode,
    #[serde(default)]
    pub style: StylePreset,
    #[serde(default)]
    pub density: DensityMode,
    pub accent_hue: u16,
    #[serde(default)]
    pub hue_locked: bool,
    pub zoom_pct: u16,
    #[serde(default)]
    pub nav_layout: NavLayout,
    #[serde(default)]
    pub rail_collapsed: bool,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            style: StylePreset::Pixel,
            density: DensityMode::Normal,
            accent_hue: 210,
            hue_locked: false,
            zoom_pct: 100,
            nav_layout: NavLayout::Top,
            rail_collapsed: false,
        }
    }
}

impl UiPrefs {
    pub fn set_hue(&mut self, hue: u16) {
        self.accent_hue = hue % 360;
    }

    pub fn set_zoom(&mut self, pct: u16) {
        self.zoom_pct = pct.clamp(70, 200);
    }

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom_pct.saturating_add(5));
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom_pct.saturating_sub(5));
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_pct = 100;
    }
}

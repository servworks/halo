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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPrefs {
    pub theme: ThemeMode,
    pub accent_hue: u16,
    pub zoom_pct: u16,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent_hue: 210,
            zoom_pct: 100,
        }
    }
}

impl UiPrefs {
    pub fn set_hue(&mut self, hue: u16) {
        self.accent_hue = hue % 360;
    }

    pub fn set_zoom(&mut self, pct: u16) {
        self.zoom_pct = pct.clamp(80, 140);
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

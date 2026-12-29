//! Renderer-agnostic core utilities, validators, formatters, palette, preferences, and transport trait.

pub mod api;
pub mod format;
pub mod palette;
pub mod prefs;

pub use api::{HaloFuture, HaloTransport, HaloTransportExt, MockHaloTransport};
pub use palette::{PaletteItem, PaletteKind, PaletteMode, PaletteState};
pub use prefs::{DensityMode, NavLayout, StylePreset, ThemeMode, UiPrefs};

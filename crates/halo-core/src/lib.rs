//! Renderer-agnostic application state stores, validators, formatters, and `HaloApi` trait.

pub mod api;
pub mod format;
pub mod palette;
pub mod prefs;
pub mod state;

pub use api::{HaloApi, HaloFuture, MockHaloApi};
pub use palette::{PaletteItem, PaletteKind, PaletteState};
pub use prefs::{ThemeMode, UiPrefs};

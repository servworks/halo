//! Halo plugin for Veco (Git, Radicle, and Forge with lazy per-tab hydration).

pub mod highlight;
pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;
#[cfg(feature = "bff")]
pub mod markdown;
#[cfg(feature = "bff")]
pub mod mermaid;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginManifest, PluginNavItem};

pub fn manifest() -> PluginManifest {
    PluginManifest::compiled("veco", "veco", "Repositories & wikis", "repo")
        .with_url("https://veco.bresilla.com/")
        .with_nav(vec![
            nav_item("profile", "Profile"),
            nav_item("issues", "Issues"),
            nav_item("patches", "Patches"),
            nav_item("explore", "Explore"),
        ])
}

fn nav_item(id: &str, label: &str) -> PluginNavItem {
    PluginNavItem {
        id: id.to_owned(),
        label: label.to_owned(),
        path: format!("/{id}"),
        endpoint: None,
        view: ExternalViewKind::Dashboard,
    }
}

//! Halo plugin for Cast (CI builds, live logs, builders, and secrets).

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginManifest, PluginNavItem};

pub fn manifest() -> PluginManifest {
    PluginManifest::compiled("cast", "cast", "CI builds & builders", "builds")
        .with_url("https://cast.bresilla.com/")
        .with_nav(vec![
            nav_item("runs", "Runs"),
            nav_item("repos", "Repos"),
            nav_item("builders", "Builders"),
            nav_item("secrets", "Secrets"),
            nav_item("ssh", "SSH Keys"),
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

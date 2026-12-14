//! Self-contained `bank` (Nix binary cache, pins, tokens, artifacts, LFS & OCI) plugin crate.

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginCommand, PluginManifest, PluginNavItem, SessionInfo};

pub fn nav_tabs_for_session(_session: Option<&SessionInfo>) -> Vec<(String, String)> {
    vec![
        ("caches".to_owned(), "Caches".to_owned()),
        ("pins".to_owned(), "Pins".to_owned()),
    ]
}

pub fn manifest() -> PluginManifest {
    let tabs = [("caches", "Caches"), ("pins", "Pins")];
    let nav = tabs
        .iter()
        .map(|(id, label)| PluginNavItem {
            id: (*id).to_owned(),
            label: (*label).to_owned(),
            path: format!("/{id}"),
            endpoint: None,
            view: ExternalViewKind::Dashboard,
        })
        .collect();
    let commands = [
        ("caches", "Caches"),
        ("pins", "Pins"),
        ("tokens", "Tokens"),
        ("artifacts", "Admin & Maintenance"),
        ("ssh", "SSH Keys"),
    ]
    .iter()
    .map(|(id, label)| PluginCommand {
        id: format!("tab:{id}"),
        label: (*label).to_owned(),
        description: "bank section".to_owned(),
        icon: "database".to_owned(),
        target: format!("tab:{id}"),
    })
    .collect();

    PluginManifest::compiled("bank", "bank", "Nix binary caches", "database")
        .with_url("https://bank.bresilla.com/")
        .with_nav(nav)
        .with_commands(commands)
}

//! Self-contained `bank` (Nix binary cache, pins, tokens, artifacts, LFS & OCI) plugin crate.

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;
#[cfg(feature = "bff")]
mod bff_ext;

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
        (
            "caches",
            "Caches",
            "database",
            "Binary caches & global path search",
        ),
        ("pins", "Pins", "pin", "Pinned closures across caches"),
        ("tokens", "Tokens", "key", "Auth tokens & JTI revocations"),
        (
            "artifacts",
            "Admin & Maintenance",
            "activity",
            "Storage analytics, GC & health",
        ),
        (
            "ssh",
            "SSH Keys",
            "shield",
            "Authorized SSH keys for bank CLI",
        ),
    ]
    .iter()
    .map(|(id, label, icon, desc)| PluginCommand {
        id: format!("tab:{id}"),
        label: (*label).to_owned(),
        description: (*desc).to_owned(),
        icon: (*icon).to_owned(),
        target: format!("tab:{id}"),
    })
    .collect();

    PluginManifest::compiled("bank", "bank", "Nix binary caches", "database")
        .with_url("https://bank.bresilla.com/")
        .with_nav(nav)
        .with_commands(commands)
}

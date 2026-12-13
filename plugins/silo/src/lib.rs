//! Self-contained `silo` (S3-compatible object storage) plugin crate.

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginCommand, PluginManifest, PluginNavItem};

pub fn manifest() -> PluginManifest {
    let tabs = [
        ("buckets", "Buckets"),
        ("keys", "Access Keys"),
        ("cluster", "Cluster"),
        ("ssh", "SSH Keys"),
    ];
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
    let commands = tabs
        .iter()
        .map(|(id, label)| PluginCommand {
            id: format!("tab:{id}"),
            label: (*label).to_owned(),
            description: "silo section".to_owned(),
            icon: "box".to_owned(),
            target: format!("tab:{id}"),
        })
        .collect();

    PluginManifest::compiled("silo", "silo", "S3 object storage", "box")
        .with_url("https://silo.bresilla.com/")
        .with_nav(nav)
        .with_commands(commands)
}

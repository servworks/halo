//! Self-contained `info` (hive, nest & dump status) plugin crate.

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginCommand, PluginManifest, PluginNavItem};

pub fn manifest() -> PluginManifest {
    let tabs = [
        ("overview", "Overview"),
        ("hive", "Hive"),
        ("nest", "Nest"),
        ("dump", "Dump Targets"),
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
            description: "info section".to_owned(),
            icon: "server".to_owned(),
            target: format!("tab:{id}"),
        })
        .collect();

    PluginManifest::compiled("info", "info", "Hive, nest & backups", "server")
        .with_url("https://info.bresilla.com/")
        .with_nav(nav)
        .with_commands(commands)
}

//! Halo plugin for Cast (CI builds, live logs, builders, and secrets).

pub mod ansi;
pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginCommand, PluginManifest, PluginNavItem, SessionInfo};

pub fn manifest() -> PluginManifest {
    let commands = [
        ("repos", "Repositories", "overview"),
        ("queues", "Queues", "builds"),
        ("builders", "Builders", "cpu"),
        ("settings", "Settings & Secrets", "settings"),
        ("ssh", "SSH Keys", "key"),
    ]
    .iter()
    .map(|(id, label, icon)| PluginCommand {
        id: format!("tab:{id}"),
        label: (*label).to_owned(),
        description: "cast section".to_owned(),
        icon: (*icon).to_owned(),
        target: format!("tab:{id}"),
    })
    .collect();

    PluginManifest::compiled("cast", "cast", "CI builds & builders", "builds")
        .with_url("https://cast.bresilla.com/")
        .with_nav(vec![
            nav_item("repos", "Repositories"),
            nav_item("queues", "Queues"),
            nav_item("builders", "Builders"),
        ])
        .with_commands(commands)
}

/// Returns the visible top-level nav tabs for the given session.
pub fn nav_tabs_for_session(session: Option<&SessionInfo>) -> Vec<(String, String)> {
    let is_admin = session.is_some_and(|s| s.is_admin || s.identity.is_admin_for("cast"));
    manifest()
        .nav
        .into_iter()
        .filter(|n| is_admin || n.id != "builders")
        .map(|n| (n.id, n.label))
        .collect()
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

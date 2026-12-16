//! Halo plugin for Cast (CI builds, live logs, builders, and secrets).

pub mod ansi;
pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{PluginCommand, PluginManifest, SessionInfo};

pub fn manifest() -> PluginManifest {
    let commands = [
        (
            "settings",
            "Settings & Secrets",
            "settings",
            "Build settings and repository secrets",
        ),
        ("ssh", "SSH Keys", "key", "Manage SSH keys for CLI login"),
    ]
    .iter()
    .map(|(id, label, icon, description)| PluginCommand {
        id: format!("tab:{id}"),
        label: (*label).to_owned(),
        description: (*description).to_owned(),
        icon: (*icon).to_owned(),
        target: format!("tab:{id}"),
    })
    .collect();

    PluginManifest::compiled("cast", "cast", "CI builds & builders", "builds")
        .with_url("https://cast.bresilla.com/")
        .with_commands(commands)
        .with_sections(&[
            (
                "repos",
                "Repositories",
                "repo",
                "Browse folders and build history",
            ),
            (
                "queues",
                "Queues",
                "builds",
                "Active builds, jobs and priorities",
            ),
            ("builders", "Builders", "cpu", "Build hosts and capacity"),
        ])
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

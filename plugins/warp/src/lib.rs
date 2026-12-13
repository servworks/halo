//! Halo plugin for Warp (mesh, tunnels, serves, SSH, posture, tokens, and audit).

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginManifest, PluginNavItem};

pub fn manifest() -> PluginManifest {
    let mut m = PluginManifest::compiled("warp", "warp", "Warp mesh & tunnels", "globe")
        .with_url("https://warp.bresilla.com/")
        .with_nav(vec![
            nav_item("overview", "Meshes"),
            nav_item("devices", "Devices"),
            nav_item("tunnels", "Expose"),
            nav_item("edges", "Edges"),
            nav_item("posture", "Security"),
            nav_item("topology", "Topology"),
        ]);
    m.admin_only = true;
    m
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

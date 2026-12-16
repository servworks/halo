//! Halo plugin for Warp (mesh, tunnels, serves, SSH, posture, tokens, and audit).

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::PluginManifest;

pub fn manifest() -> PluginManifest {
    let mut m = PluginManifest::compiled("warp", "warp", "Warp mesh & tunnels", "globe")
        .with_url("https://warp.bresilla.com/")
        .with_sections(&[
            ("overview", "Meshes", "globe", "Networks and membership"),
            (
                "devices",
                "Devices",
                "server",
                "Clients, addresses and connection status",
            ),
            (
                "tunnels",
                "Expose",
                "broadcast",
                "Public tunnels and shared services",
            ),
            ("edges", "Edges", "branch", "Edge nodes and routes"),
            (
                "posture",
                "Security",
                "shield",
                "Device posture and access policies",
            ),
            (
                "topology",
                "Topology",
                "fork",
                "Map connections between devices",
            ),
        ]);
    m.admin_only = true;
    m
}

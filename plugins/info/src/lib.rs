//! Self-contained `info` (hive, nest & dump status) plugin crate.

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::PluginManifest;

pub fn manifest() -> PluginManifest {
    PluginManifest::compiled("info", "info", "Hive, nest & backups", "server")
        .with_url("https://info.bresilla.com/")
        .with_sections(&[
            ("hive", "Hive", "server", "Host metrics and service health"),
            ("nest", "Nest", "disk", "Storage and disk health"),
            ("dump", "Dump", "drive", "Backup targets and recent runs"),
            (
                "theme",
                "Theme",
                "palette",
                "Style, color mode, accent and zoom",
            ),
        ])
}

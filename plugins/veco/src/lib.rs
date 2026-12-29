//! Halo plugin for Veco (Git, Radicle, and Forge with lazy per-tab hydration).

pub mod highlight;
pub mod protocol;
#[cfg(any(test, feature = "web"))]
mod source;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;
#[cfg(feature = "bff")]
pub mod markdown;
#[cfg(feature = "bff")]
pub mod mermaid;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::PluginManifest;

pub fn manifest() -> PluginManifest {
    PluginManifest::compiled("veco", "veco", "Repositories & wikis", "repo")
        .with_url("https://veco.bresilla.com/")
        .with_sections(&[
            (
                "workspace",
                "Workspace",
                "repo",
                "Your inbox, reviews and projects",
            ),
            (
                "profile",
                "Profile",
                "user",
                "Your repositories and activity",
            ),
            (
                "issues",
                "Issues",
                "issue",
                "Track issues across repositories",
            ),
            ("patches", "Patches", "pr", "Review proposed changes"),
            (
                "explore",
                "Explore",
                "globe",
                "Discover public repositories",
            ),
            (
                "radicle",
                "Radicle",
                "radicle",
                "P2P seed node & community repos",
            ),
        ])
}

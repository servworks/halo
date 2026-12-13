//! Halo plugin for Gate (Kanidm identity directory, PQ JWS tokens, revocations, and policies).

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginManifest, PluginNavItem};

pub fn manifest() -> PluginManifest {
    PluginManifest::compiled("gate", "gate", "Identity & passkeys", "user")
        .with_url("https://gate.bresilla.com/ui/apps")
        .with_nav(vec![
            nav_item("overview", "Overview"),
            nav_item("persons", "Persons"),
            nav_item("groups", "Groups"),
            nav_item("oauth2", "OAuth2"),
            nav_item("tokens", "PQ Tokens"),
            nav_item("policies", "Policies"),
            nav_item("ssh", "SSH Keys"),
        ])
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

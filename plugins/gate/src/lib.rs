//! Halo plugin for Gate (Kanidm identity directory, PQ JWS tokens, revocations, and policies).

pub mod jws;
pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginCommand, PluginManifest, PluginNavItem};

pub fn manifest() -> PluginManifest {
    PluginManifest::compiled("gate", "gate", "Identity & passkeys", "user")
        .with_url("https://gate.bresilla.com/ui/apps")
        .with_nav(vec![
            nav_item("overview", "Apps"),
            nav_item("persons", "People"),
            nav_item("groups", "Groups"),
            nav_item("oauth2", "OAuth2"),
            nav_item("service_accounts", "Service Accounts"),
            nav_item("system", "System"),
        ])
        .with_commands(vec![
            cmd(
                "gate:overview",
                "Apps & My Account",
                "SSO launcher, CLI login & active tokens",
                "overview",
                "tab:overview",
            ),
            cmd(
                "gate:persons",
                "People",
                "Manage Kanidm directory persons & passkeys",
                "user",
                "tab:persons",
            ),
            cmd(
                "gate:groups",
                "Groups",
                "Manage Kanidm groups & account policies",
                "users",
                "tab:groups",
            ),
            cmd(
                "gate:oauth2",
                "OAuth2 Clients",
                "Configure OIDC applications, scopes & claims",
                "shield",
                "tab:oauth2",
            ),
            cmd(
                "gate:sa",
                "Service Accounts",
                "Manage service accounts & API tokens",
                "bot",
                "tab:service_accounts",
            ),
            cmd(
                "gate:domain",
                "Domain & JWKS",
                "Kanidm domain, telemetry & PQ key rotation",
                "settings",
                "tab:system:domain",
            ),
            cmd(
                "gate:tokens",
                "PQ Tokens",
                "Mint and revoke ML-DSA-65 / HS512 tokens",
                "key",
                "tab:system:tokens",
            ),
            cmd(
                "gate:inspector",
                "Token Inspector",
                "Decode PQ JWS & RFC 8693 token exchange",
                "search",
                "tab:system:inspector",
            ),
            cmd(
                "gate:revocations",
                "Revocations",
                "Revoked token JTI timeline & tombstones",
                "history",
                "tab:system:revocations",
            ),
            cmd(
                "gate:policies",
                "Group Policies",
                "Servworks group-to-claims authorization policies",
                "lock",
                "tab:system:policies",
            ),
            cmd(
                "gate:recycle",
                "Recycle Bin",
                "Revive soft-deleted Kanidm objects",
                "trash",
                "tab:system:recycle",
            ),
            cmd(
                "gate:ssh",
                "SSH Keys",
                "Manage Gate SSH login keys",
                "key",
                "tab:ssh",
            ),
            cmd(
                "gate:new-person",
                "New Person",
                "Create a Kanidm person account",
                "plus",
                "tab:new:person",
            ),
            cmd(
                "gate:new-group",
                "New Group",
                "Create a Kanidm group",
                "plus",
                "tab:new:group",
            ),
            cmd(
                "gate:new-oauth2",
                "New OAuth2 Client",
                "Register a new OIDC client",
                "plus",
                "tab:new:oauth2",
            ),
            cmd(
                "gate:new-token",
                "Mint PQ Token",
                "Issue a new ML-DSA-65 or HS512 token",
                "plus",
                "tab:new:token",
            ),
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

fn cmd(id: &str, label: &str, description: &str, icon: &str, target: &str) -> PluginCommand {
    PluginCommand {
        id: id.to_owned(),
        label: label.to_owned(),
        description: description.to_owned(),
        icon: icon.to_owned(),
        target: target.to_owned(),
    }
}

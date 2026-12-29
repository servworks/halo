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

use halo_protocol::{PluginManifest, SessionInfo};

pub fn manifest() -> PluginManifest {
    PluginManifest::compiled("veco", "veco", "Repositories & wikis", "repo")
        .with_url("https://veco.bresilla.com/")
        .with_sections(&[
            (
                "explore",
                "Explore",
                "globe",
                "Repositories, live activity & workspace",
            ),
            (
                "profile",
                "Profile",
                "user",
                "Your repositories and activity",
            ),
            (
                "orgs",
                "Organizations",
                "org",
                "Browse organizations and folder trees",
            ),
            (
                "issues",
                "Issues",
                "issue",
                "Track issues across repositories",
            ),
            ("patches", "Patches", "pr", "Review proposed changes"),
            (
                "radicle",
                "Radicle",
                "radicle",
                "P2P seed node & community repos",
            ),
        ])
}

/// Maps sub-tab identifiers to their owning top-level navigation section.
pub fn nav_section(tab: &str) -> &str {
    match tab.split(':').next().unwrap_or(tab) {
        "new-repo" | "workspace" => "explore",
        "new-org" => "orgs",
        section => section,
    }
}

/// Returns top-level navigation slots visible for the current session.
pub fn nav_tabs_for_session(session: Option<&SessionInfo>) -> Vec<(String, String)> {
    let signed_in = session
        .and_then(|s| s.identity.user.as_deref())
        .is_some_and(|u| !u.is_empty());
    if signed_in {
        manifest()
            .nav
            .into_iter()
            .map(|n| (n.id, n.label))
            .collect()
    } else {
        vec![
            ("explore".to_owned(), "Explore".to_owned()),
            ("radicle".to_owned(), "Radicle".to_owned()),
        ]
    }
}

#[cfg(test)]
mod nav_tests {
    use super::*;
    use halo_protocol::Identity;

    fn signed_in_session() -> SessionInfo {
        SessionInfo {
            app: "veco".to_owned(),
            identity: Identity {
                user: Some("alice".to_owned()),
                roles: Default::default(),
            },
            is_admin: false,
            csrf_token: String::new(),
            sign_out_url: String::new(),
            login_url: String::new(),
            version: String::new(),
        }
    }

    #[test]
    fn nav_tabs_order_for_signed_in_and_signed_out() {
        let signed_in = nav_tabs_for_session(Some(&signed_in_session()));
        let expected_signed_in: Vec<(String, String)> = [
            ("explore", "Explore"),
            ("profile", "Profile"),
            ("orgs", "Organizations"),
            ("issues", "Issues"),
            ("patches", "Patches"),
            ("radicle", "Radicle"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        assert_eq!(signed_in, expected_signed_in);

        let signed_out = nav_tabs_for_session(None);
        assert_eq!(
            signed_out,
            vec![
                ("explore".to_owned(), "Explore".to_owned()),
                ("radicle".to_owned(), "Radicle".to_owned()),
            ]
        );
        assert!(!signed_out.iter().any(|(id, _)| id == "orgs"));

        let anon = SessionInfo {
            identity: Identity {
                user: Some(String::new()),
                roles: Default::default(),
            },
            ..signed_in_session()
        };
        assert_eq!(nav_tabs_for_session(Some(&anon)), signed_out);
    }

    #[test]
    fn nav_section_maps_drawer_and_workspace_routes() {
        assert_eq!(nav_section("new-repo"), "explore");
        assert_eq!(nav_section("workspace"), "explore");
        assert_eq!(nav_section("workspace:inbox"), "explore");
        assert_eq!(nav_section("workspace:reviews"), "explore");
        assert_eq!(nav_section("new-org"), "orgs");
        assert_eq!(nav_section("orgs"), "orgs");
        assert_eq!(nav_section("profile"), "profile");
        assert_eq!(nav_section("radicle"), "radicle");
    }
}

//! Self-contained `silo` (S3-compatible object storage) plugin crate.

pub mod protocol;
pub mod state;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{ExternalViewKind, PluginCommand, PluginManifest, PluginNavItem, SessionInfo};

pub fn manifest() -> PluginManifest {
    let tabs = [("buckets", "Buckets"), ("cluster", "Cluster")];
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
    let mut commands: Vec<PluginCommand> = tabs
        .iter()
        .map(|(id, label)| PluginCommand {
            id: format!("tab:{id}"),
            label: (*label).to_owned(),
            description: "silo section".to_owned(),
            icon: "box".to_owned(),
            target: format!("tab:{id}"),
        })
        .collect();
    commands.extend([
        PluginCommand {
            id: "tab:keys".to_owned(),
            label: "Access Keys".to_owned(),
            description: "Manage S3 access keys and STS credentials".to_owned(),
            icon: "key".to_owned(),
            target: "tab:keys".to_owned(),
        },
        PluginCommand {
            id: "tab:ssh".to_owned(),
            label: "SSH Keys".to_owned(),
            description: "Manage SSH keys for CLI login".to_owned(),
            icon: "key".to_owned(),
            target: "tab:ssh".to_owned(),
        },
        PluginCommand {
            id: "tab:new-bucket".to_owned(),
            label: "New bucket".to_owned(),
            description: "Create an S3 bucket".to_owned(),
            icon: "plus".to_owned(),
            target: "tab:new-bucket".to_owned(),
        },
        PluginCommand {
            id: "tab:new-key".to_owned(),
            label: "New access key".to_owned(),
            description: "Create a scoped or full-access S3 key".to_owned(),
            icon: "key".to_owned(),
            target: "tab:new-key".to_owned(),
        },
        PluginCommand {
            id: "tab:mint-sts".to_owned(),
            label: "Mint STS credentials".to_owned(),
            description: "Issue short-lived ephemeral S3 session credentials".to_owned(),
            icon: "key".to_owned(),
            target: "tab:mint-sts".to_owned(),
        },
    ]);

    PluginManifest::compiled("silo", "silo", "S3 object storage", "box")
        .with_url("https://silo.bresilla.com/")
        .with_nav(nav)
        .with_commands(commands)
}

/// Returns navigation tabs visible for the given session, hiding admin-only tabs from non-admins.
pub fn nav_tabs_for_session(session: Option<&SessionInfo>) -> Vec<(String, String)> {
    let is_admin = session.is_some_and(|s| s.is_admin || s.identity.is_admin_for("silo"));
    manifest()
        .nav
        .into_iter()
        .filter(|n| is_admin || n.id != "cluster")
        .map(|n| (n.id, n.label))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use halo_protocol::Identity;
    use std::collections::BTreeSet;

    fn make_session(user: Option<&str>, roles: &[&str], is_admin: bool) -> SessionInfo {
        SessionInfo {
            app: "silo".to_owned(),
            identity: Identity {
                user: user.map(str::to_owned),
                roles: roles
                    .iter()
                    .map(|r| (*r).to_owned())
                    .collect::<BTreeSet<_>>(),
            },
            is_admin,
            csrf_token: "tok".to_owned(),
            login_url: "/login".to_owned(),
            sign_out_url: "/logout".to_owned(),
            version: "test".to_owned(),
        }
    }

    #[test]
    fn nav_tabs_hide_cluster_for_non_admins() {
        assert_eq!(
            nav_tabs_for_session(None),
            vec![("buckets".into(), "Buckets".into())]
        );
        let reader = make_session(Some("alice"), &["readonly"], false);
        assert_eq!(
            nav_tabs_for_session(Some(&reader)),
            vec![("buckets".into(), "Buckets".into())]
        );
        let writer = make_session(Some("bob"), &["readwrite"], false);
        assert_eq!(
            nav_tabs_for_session(Some(&writer)),
            vec![("buckets".into(), "Buckets".into())]
        );
    }

    #[test]
    fn nav_tabs_show_cluster_for_admins() {
        let admin = make_session(Some("bresilla"), &["consoleAdmin"], false);
        assert_eq!(
            nav_tabs_for_session(Some(&admin)),
            vec![
                ("buckets".into(), "Buckets".into()),
                ("cluster".into(), "Cluster".into())
            ]
        );
        let silo_admin = make_session(Some("ops"), &["silo_admin"], true);
        assert_eq!(
            nav_tabs_for_session(Some(&silo_admin)),
            vec![
                ("buckets".into(), "Buckets".into()),
                ("cluster".into(), "Cluster".into())
            ]
        );
    }
}

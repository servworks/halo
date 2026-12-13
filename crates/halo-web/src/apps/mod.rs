//! Thin Dioxus view dispatchers for all 7 Servworks applications.

pub mod bank;
pub mod cast;
pub mod gate;
pub mod info;
pub mod silo;
pub mod veco;
pub mod warp;

use halo_protocol::AppKind;

pub fn nav_tabs_for(app: AppKind) -> Vec<(String, String)> {
    match app {
        AppKind::Info => vec![
            ("overview".into(), "Overview".into()),
            ("hive".into(), "Hive".into()),
            ("nest".into(), "Nest".into()),
            ("dump".into(), "Dump Targets".into()),
        ],
        AppKind::Silo => vec![
            ("buckets".into(), "Buckets".into()),
            ("keys".into(), "Access Keys".into()),
            ("cluster".into(), "Cluster".into()),
            ("ssh".into(), "SSH Keys".into()),
        ],
        AppKind::Bank => vec![
            ("caches".into(), "Caches".into()),
            ("pins".into(), "Pins".into()),
            ("tokens".into(), "Tokens".into()),
            ("artifacts".into(), "Artifacts & OCI".into()),
            ("ssh".into(), "SSH Keys".into()),
        ],
        AppKind::Cast => vec![
            ("runs".into(), "Runs".into()),
            ("repos".into(), "Repos".into()),
            ("builders".into(), "Builders".into()),
            ("secrets".into(), "Secrets".into()),
            ("ssh".into(), "SSH Keys".into()),
        ],
        AppKind::Warp => vec![
            ("overview".into(), "Overview".into()),
            ("devices".into(), "Devices".into()),
            ("tunnels".into(), "Tunnels & Serves".into()),
            ("ssh".into(), "SSH & Transfers".into()),
            ("posture".into(), "Posture & Tokens".into()),
            ("audit".into(), "Audit".into()),
            ("sshkeys".into(), "SSH Keys".into()),
        ],
        AppKind::Gate => vec![
            ("overview".into(), "Overview".into()),
            ("persons".into(), "Persons".into()),
            ("groups".into(), "Groups".into()),
            ("oauth2".into(), "OAuth2".into()),
            ("tokens".into(), "PQ Tokens".into()),
            ("policies".into(), "Policies".into()),
            ("ssh".into(), "SSH Keys".into()),
        ],
        AppKind::Veco => vec![
            ("repos".into(), "Repositories".into()),
            ("search".into(), "Search".into()),
            ("trash".into(), "Trash".into()),
            ("ops".into(), "ACL & Doctor".into()),
            ("tokens".into(), "Tokens & SSH".into()),
        ],
    }
}

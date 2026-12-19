//! Self-contained `desk` (project management, ticketing, cycles, roadmaps & reports) plugin crate.

pub mod protocol;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{PluginCommand, PluginManifest, SessionInfo};

pub fn manifest() -> PluginManifest {
    let commands = vec![
        PluginCommand {
            id: "tab:dashboard".to_owned(),
            label: "Dashboard".to_owned(),
            description: "Project KPIs, workload & SLA health".to_owned(),
            icon: "overview".to_owned(),
            target: "tab:dashboard".to_owned(),
        },
        PluginCommand {
            id: "tab:board".to_owned(),
            label: "Kanban Board".to_owned(),
            description: "Swimlanes, WIP limits & intra-column LexoRank drag-and-drop".to_owned(),
            icon: "kanban".to_owned(),
            target: "tab:board".to_owned(),
        },
        PluginCommand {
            id: "tab:backlog".to_owned(),
            label: "Scrum Backlog".to_owned(),
            description: "Drag-and-drop sprint planning across cycles & backlog".to_owned(),
            icon: "attrs".to_owned(),
            target: "tab:backlog".to_owned(),
        },
        PluginCommand {
            id: "tab:list".to_owned(),
            label: "Ticket List & DQL".to_owned(),
            description: "Search, saved views & bulk-edit tickets with DQL".to_owned(),
            icon: "filter".to_owned(),
            target: "tab:list".to_owned(),
        },
        PluginCommand {
            id: "tab:cycles".to_owned(),
            label: "Cycles".to_owned(),
            description: "Active & upcoming cycles with rollover".to_owned(),
            icon: "clock".to_owned(),
            target: "tab:cycles".to_owned(),
        },
        PluginCommand {
            id: "tab:roadmap".to_owned(),
            label: "Gantt Roadmap".to_owned(),
            description: "Timeline bars, Bank releases & changelogs".to_owned(),
            icon: "milestone".to_owned(),
            target: "tab:roadmap".to_owned(),
        },
        PluginCommand {
            id: "tab:reports".to_owned(),
            label: "Agile Reports".to_owned(),
            description: "Burndown, Burnup, Velocity, CFD & Cycle Time charts".to_owned(),
            icon: "builds".to_owned(),
            target: "tab:reports".to_owned(),
        },
        PluginCommand {
            id: "tab:calendar".to_owned(),
            label: "Calendar".to_owned(),
            description: "Due-date and milestone calendar grid".to_owned(),
            icon: "clock".to_owned(),
            target: "tab:calendar".to_owned(),
        },
        PluginCommand {
            id: "tab:triage".to_owned(),
            label: "Triage Queue".to_owned(),
            description: "Review incoming issues, intake submissions & Cast incidents".to_owned(),
            icon: "filter".to_owned(),
            target: "tab:triage".to_owned(),
        },
        PluginCommand {
            id: "tab:inbox".to_owned(),
            label: "Inbox".to_owned(),
            description: "Assigned tickets, watched updates & @mentions".to_owned(),
            icon: "comment".to_owned(),
            target: "tab:inbox".to_owned(),
        },
        PluginCommand {
            id: "tab:new-ticket".to_owned(),
            label: "New ticket".to_owned(),
            description: "Create an issue, bug, story, or epic".to_owned(),
            icon: "plus".to_owned(),
            target: "tab:new-ticket".to_owned(),
        },
        PluginCommand {
            id: "tab:new-project".to_owned(),
            label: "New project".to_owned(),
            description: "Create a new Desk project".to_owned(),
            icon: "folder".to_owned(),
            target: "tab:new-project".to_owned(),
        },
        PluginCommand {
            id: "tab:ssh".to_owned(),
            label: "SSH Keys".to_owned(),
            description: "Manage SSH keys for desk CLI login".to_owned(),
            icon: "key".to_owned(),
            target: "tab:ssh".to_owned(),
        },
    ];

    PluginManifest::compiled("desk", "desk", "Projects, issues & roadmaps", "kanban")
        .with_url("https://desk.bresilla.com/")
        .with_commands(commands)
        .with_sections(&[
            ("board", "Board", "kanban", "Kanban workflow board"),
            ("backlog", "Backlog", "attrs", "Scrum sprint backlog"),
            ("list", "List", "filter", "DQL ticket list & bulk actions"),
            ("cycles", "Cycles", "clock", "Active & upcoming cycles"),
            (
                "roadmap",
                "Roadmap",
                "milestone",
                "Gantt timeline & releases",
            ),
            (
                "reports",
                "Reports",
                "builds",
                "Burndown, Velocity, CFD & Cycle Time",
            ),
            (
                "dashboard",
                "Dashboard",
                "overview",
                "Project KPIs & SLA health",
            ),
            ("calendar", "Calendar", "clock", "Due-date schedule"),
            ("triage", "Triage", "filter", "Incoming triage queue"),
            (
                "inbox",
                "Inbox",
                "comment",
                "Mentions & watched notifications",
            ),
            (
                "settings",
                "Settings",
                "settings",
                "Workflows, fields, automations & RBAC",
            ),
        ])
}

pub fn nav_tabs_for_session(_session: Option<&SessionInfo>) -> Vec<(String, String)> {
    manifest()
        .nav
        .into_iter()
        .map(|n| (n.id, n.label))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_exposes_desk_sections_and_commands() {
        let m = manifest();
        assert_eq!(m.id, "desk");
        for sec in [
            "board",
            "backlog",
            "list",
            "cycles",
            "roadmap",
            "reports",
            "dashboard",
            "calendar",
            "triage",
            "inbox",
            "settings",
        ] {
            assert!(m.nav.iter().any(|n| n.id == sec), "missing section {sec}");
        }
        assert!(!m.commands.is_empty());
        assert_eq!(nav_tabs_for_session(None).len(), m.nav.len());
    }
}

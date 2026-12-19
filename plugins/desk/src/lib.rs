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
            id: "tab:work:board".to_owned(),
            label: "Kanban Board".to_owned(),
            description: "Swimlanes, WIP limits & intra-column LexoRank drag-and-drop".to_owned(),
            icon: "kanban".to_owned(),
            target: "tab:work:board".to_owned(),
        },
        PluginCommand {
            id: "tab:work:backlog".to_owned(),
            label: "Scrum Backlog".to_owned(),
            description: "Drag-and-drop sprint planning across cycles & backlog".to_owned(),
            icon: "attrs".to_owned(),
            target: "tab:work:backlog".to_owned(),
        },
        PluginCommand {
            id: "tab:work:list".to_owned(),
            label: "Ticket List & DQL".to_owned(),
            description: "Search, saved views & bulk-edit tickets with DQL".to_owned(),
            icon: "filter".to_owned(),
            target: "tab:work:list".to_owned(),
        },
        PluginCommand {
            id: "tab:plan:cycles".to_owned(),
            label: "Cycles".to_owned(),
            description: "Active & upcoming cycles with rollover".to_owned(),
            icon: "clock".to_owned(),
            target: "tab:plan:cycles".to_owned(),
        },
        PluginCommand {
            id: "tab:plan:roadmap".to_owned(),
            label: "Gantt Roadmap".to_owned(),
            description: "Timeline bars, Bank releases & changelogs".to_owned(),
            icon: "milestone".to_owned(),
            target: "tab:plan:roadmap".to_owned(),
        },
        PluginCommand {
            id: "tab:plan:calendar".to_owned(),
            label: "Calendar".to_owned(),
            description: "Due-date and milestone calendar grid".to_owned(),
            icon: "clock".to_owned(),
            target: "tab:plan:calendar".to_owned(),
        },
        PluginCommand {
            id: "tab:insights:dashboard".to_owned(),
            label: "Dashboard".to_owned(),
            description: "Project KPIs, workload & SLA health".to_owned(),
            icon: "overview".to_owned(),
            target: "tab:insights:dashboard".to_owned(),
        },
        PluginCommand {
            id: "tab:insights:reports".to_owned(),
            label: "Agile Reports".to_owned(),
            description: "Burndown, Burnup, Velocity, CFD & Cycle Time charts".to_owned(),
            icon: "builds".to_owned(),
            target: "tab:insights:reports".to_owned(),
        },
        PluginCommand {
            id: "tab:inbox:notifications".to_owned(),
            label: "Notifications".to_owned(),
            description: "Assigned tickets, watched updates & @mentions".to_owned(),
            icon: "comment".to_owned(),
            target: "tab:inbox:notifications".to_owned(),
        },
        PluginCommand {
            id: "tab:inbox:triage".to_owned(),
            label: "Triage Queue".to_owned(),
            description: "Review incoming issues, intake submissions & Cast incidents".to_owned(),
            icon: "filter".to_owned(),
            target: "tab:inbox:triage".to_owned(),
        },
        PluginCommand {
            id: "tab:settings:general".to_owned(),
            label: "Project Settings".to_owned(),
            description: "Workflows, fields, automations, SLAs & RBAC".to_owned(),
            icon: "settings".to_owned(),
            target: "tab:settings:general".to_owned(),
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
            ("work", "Work", "kanban", "Board, Backlog & Ticket List"),
            ("plan", "Plan", "milestone", "Cycles, Roadmap & Calendar"),
            (
                "insights",
                "Insights",
                "overview",
                "Dashboard & Agile Reports",
            ),
            ("inbox", "Inbox", "comment", "Notifications & Triage Queue"),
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
        assert!(m.nav.len() <= 5, "top-level nav must stay at most 5 tabs");
        for sec in ["work", "plan", "insights", "inbox", "settings"] {
            assert!(m.nav.iter().any(|n| n.id == sec), "missing section {sec}");
        }
        assert!(!m.commands.is_empty());
        assert_eq!(nav_tabs_for_session(None).len(), m.nav.len());
    }
}

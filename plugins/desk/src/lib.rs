//! Self-contained `desk` (Jira-style project management, ticketing, sprints, timeline & reports) plugin crate.

pub mod protocol;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod web;

use halo_protocol::{PluginCommand, PluginManifest, SessionInfo};

pub fn manifest() -> PluginManifest {
    let commands = vec![
        PluginCommand {
            id: "tab:board".to_owned(),
            label: "Board".to_owned(),
            description: "Active sprint & Kanban board with swimlanes and drag-and-drop".to_owned(),
            icon: "kanban".to_owned(),
            target: "tab:board".to_owned(),
        },
        PluginCommand {
            id: "tab:backlog".to_owned(),
            label: "Backlog".to_owned(),
            description: "Sprint planning, epics panel & drag-and-drop backlog".to_owned(),
            icon: "attrs".to_owned(),
            target: "tab:backlog".to_owned(),
        },
        PluginCommand {
            id: "tab:plans".to_owned(),
            label: "Plans".to_owned(),
            description: "Deterministic plans, long-term roadmaps, waves, checks & artifacts"
                .to_owned(),
            icon: "milestone".to_owned(),
            target: "tab:plans".to_owned(),
        },
        PluginCommand {
            id: "tab:agents".to_owned(),
            label: "Agents".to_owned(),
            description: "Tracked agents (DESK_ID), active leases, todos, gaps & workload"
                .to_owned(),
            icon: "user".to_owned(),
            target: "tab:agents".to_owned(),
        },
        PluginCommand {
            id: "tab:summary".to_owned(),
            label: "Project Summary".to_owned(),
            description: "Status donut, priority breakdown & team workload".to_owned(),
            icon: "overview".to_owned(),
            target: "tab:summary".to_owned(),
        },
        PluginCommand {
            id: "tab:timeline".to_owned(),
            label: "Timeline".to_owned(),
            description: "Epics & release roadmap Gantt view".to_owned(),
            icon: "milestone".to_owned(),
            target: "tab:timeline".to_owned(),
        },
        PluginCommand {
            id: "tab:list".to_owned(),
            label: "List".to_owned(),
            description: "Inline-editable issue spreadsheet & bulk actions".to_owned(),
            icon: "filter".to_owned(),
            target: "tab:list".to_owned(),
        },
        PluginCommand {
            id: "tab:filters".to_owned(),
            label: "Filters & Issue Navigator".to_owned(),
            description: "JQL/DQL search, saved filters & split issue view".to_owned(),
            icon: "search".to_owned(),
            target: "tab:filters".to_owned(),
        },
        PluginCommand {
            id: "tab:releases".to_owned(),
            label: "Releases".to_owned(),
            description: "Versions, Bank releases & auto-generated changelogs".to_owned(),
            icon: "tag".to_owned(),
            target: "tab:releases".to_owned(),
        },
        PluginCommand {
            id: "tab:code".to_owned(),
            label: "Code".to_owned(),
            description: "Bound Git repository, .git sync & linked commits/CI".to_owned(),
            icon: "branch".to_owned(),
            target: "tab:code".to_owned(),
        },
        PluginCommand {
            id: "tab:calendar".to_owned(),
            label: "Calendar".to_owned(),
            description: "Due-date and release calendar schedule".to_owned(),
            icon: "clock".to_owned(),
            target: "tab:calendar".to_owned(),
        },
        PluginCommand {
            id: "tab:reports".to_owned(),
            label: "Reports".to_owned(),
            description: "Burndown, Burnup, Velocity, CFD & Cycle Time charts".to_owned(),
            icon: "builds".to_owned(),
            target: "tab:reports".to_owned(),
        },
        PluginCommand {
            id: "tab:your-work".to_owned(),
            label: "Your work".to_owned(),
            description: "Recent projects, assigned issues, notifications & triage".to_owned(),
            icon: "user".to_owned(),
            target: "tab:your-work".to_owned(),
        },
        PluginCommand {
            id: "tab:projects".to_owned(),
            label: "All projects".to_owned(),
            description: "Directory of all Git-backed projects".to_owned(),
            icon: "folder".to_owned(),
            target: "tab:projects".to_owned(),
        },
        PluginCommand {
            id: "tab:settings:general".to_owned(),
            label: "Project settings".to_owned(),
            description: "Git repository, workflows, fields, automations & access".to_owned(),
            icon: "settings".to_owned(),
            target: "tab:settings:general".to_owned(),
        },
        PluginCommand {
            id: "tab:new-ticket".to_owned(),
            label: "Create issue".to_owned(),
            description: "Open Jira Create Issue modal (shortcut: c)".to_owned(),
            icon: "plus".to_owned(),
            target: "tab:new-ticket".to_owned(),
        },
        PluginCommand {
            id: "tab:new-project".to_owned(),
            label: "Create project".to_owned(),
            description: "Create a new Git-backed Desk project".to_owned(),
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
            (
                "your-work",
                "Your work",
                "user",
                "Recent projects, assigned issues & inbox",
            ),
            (
                "projects",
                "Projects",
                "kanban",
                "Project workspace, board, backlog & timeline",
            ),
            (
                "filters",
                "Filters",
                "filter",
                "Issue navigator, DQL search & saved filters",
            ),
            (
                "dashboards",
                "Dashboards",
                "overview",
                "Project summary & agile reports",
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
        for sec in ["your-work", "projects", "filters", "dashboards"] {
            assert!(m.nav.iter().any(|n| n.id == sec), "missing section {sec}");
        }
        assert!(
            !m.nav.iter().any(|n| n.id == "settings"),
            "settings belongs in the user account menu"
        );
        assert!(!m.commands.is_empty());
        assert!(
            m.commands.iter().any(|c| c.id == "tab:agents"),
            "missing tab:agents command"
        );
        assert_eq!(nav_tabs_for_session(None).len(), m.nav.len());
    }

    #[test]
    fn agent_and_horizon_dtos_deserialize() {
        let ticket: crate::protocol::TicketSummary = serde_json::from_value(serde_json::json!({
            "id": "t1",
            "project_id": "p1",
            "project_key": "DESK",
            "number": 1,
            "key_text": "DESK-1",
            "kind": "plan",
            "title": "Long term plan",
            "state_id": "s1",
            "priority": "high",
            "plan_horizon": "long_term"
        }))
        .unwrap();
        assert_eq!(ticket.plan_horizon, "long_term");

        let agent: crate::protocol::AgentSummary = serde_json::from_value(serde_json::json!({
            "id": "agent15",
            "display_name": "Agent 15",
            "role": "coder",
            "status": "working",
            "capabilities": ["rust", "nix"],
            "assigned_open_count": 3,
            "todo_open_count": 2,
            "gap_open_count": 1
        }))
        .unwrap();
        assert_eq!(agent.id, "agent15");
        assert_eq!(agent.status, "working");
        assert_eq!(agent.todo_open_count, 2);
        assert_eq!(agent.gap_open_count, 1);
    }
}

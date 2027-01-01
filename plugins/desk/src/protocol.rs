//! Shared DTOs exchanged between `desk` BFF and Dioxus WASM frontend.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub next_issue_number: i64,
    #[serde(default)]
    pub git_provider: String,
    #[serde(default)]
    pub git_account_id: Option<String>,
    #[serde(default)]
    pub repo_binding: Option<String>,
    #[serde(default)]
    pub repo_url: Option<String>,
    #[serde(default)]
    pub storage_mode: String,
    #[serde(default)]
    pub git_ref: String,
    #[serde(default)]
    pub last_git_sync_at: Option<String>,
    #[serde(default)]
    pub last_git_sync_sha: Option<String>,
    #[serde(default)]
    pub last_git_sync_error: Option<String>,
    #[serde(default)]
    pub enforce_transitions: i64,
    #[serde(default)]
    pub artifact_retention_days: Option<i64>,
    #[serde(default)]
    pub require_checks_on_close: i64,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl Project {
    pub fn has_bound_repo(&self) -> bool {
        self.repo_binding
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
            || self
                .repo_url
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
    }

    pub fn effective_storage_mode(&self) -> &str {
        if self.storage_mode == "git" {
            "git"
        } else {
            "local"
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GitStateSummary {
    #[serde(default)]
    pub project_key: String,
    #[serde(default)]
    pub git_provider: String,
    #[serde(default)]
    pub repo_binding: Option<String>,
    #[serde(default)]
    pub repo_url: Option<String>,
    #[serde(default)]
    pub storage_mode: String,
    #[serde(default)]
    pub git_ref: String,
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub ticket_files: Vec<String>,
    #[serde(default)]
    pub last_git_sync_at: Option<String>,
    #[serde(default)]
    pub last_git_sync_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GitRepoOption {
    #[serde(default)]
    pub provider: String,
    pub full_name: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub clone_url: String,
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub private: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GitRepoListResponse {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub auth_configured: bool,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub repos: Vec<GitRepoOption>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GitAccount {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub auth_mode: String,
    #[serde(default)]
    pub has_token: bool,
    #[serde(default)]
    pub token_hint: String,
    #[serde(default)]
    pub has_ssh_key: bool,
    #[serde(default)]
    pub ssh_public_key: String,
    #[serde(default)]
    pub ssh_port: Option<i64>,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerSshKeyInfo {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub ssh_user: String,
    #[serde(default)]
    pub ssh_port: Option<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkflowState {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub slug: String,
    pub category: String,
    pub color: String,
    pub position: i64,
    #[serde(default)]
    pub wip_limit: Option<i64>,
    #[serde(default)]
    pub is_default: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkflowTransition {
    pub id: String,
    pub project_id: String,
    #[serde(default)]
    pub from_state_id: Option<String>,
    pub to_state_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub conditions_json: String,
    #[serde(default)]
    pub validators_json: String,
    #[serde(default)]
    pub post_functions_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    pub project_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub lead: Option<String>,
    #[serde(default)]
    pub default_assignee_mode: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomField {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub slug: String,
    pub field_type: String,
    #[serde(default)]
    pub options_json: String,
    #[serde(default)]
    pub required: i64,
    #[serde(default)]
    pub position: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomFieldValue {
    pub field_id: String,
    pub slug: String,
    pub name: String,
    pub field_type: String,
    pub value: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketTemplate {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub kind: String,
    pub priority: String,
    #[serde(default)]
    pub title_prefix: String,
    #[serde(default)]
    pub body_md: String,
    #[serde(default)]
    pub labels_json: String,
    #[serde(default)]
    pub checklist_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AutomationRule {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub enabled: i64,
    pub trigger_event: String,
    #[serde(default)]
    pub condition_json: String,
    pub action_type: String,
    #[serde(default)]
    pub action_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SlaPolicy {
    pub id: String,
    pub project_id: String,
    pub name: String,
    #[serde(default)]
    pub match_dql: String,
    #[serde(default)]
    pub first_response_mins: Option<i64>,
    #[serde(default)]
    pub resolution_mins: Option<i64>,
    #[serde(default)]
    pub pause_categories_json: String,
    pub enabled: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectMember {
    pub project_id: String,
    pub principal: String,
    pub principal_kind: String,
    pub role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IntakeForm {
    pub id: String,
    pub project_id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub default_kind: String,
    pub default_priority: String,
    pub public_enabled: i64,
    pub require_auth: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectDetail {
    pub project: Project,
    #[serde(default)]
    pub states: Vec<WorkflowState>,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub fields: Vec<CustomField>,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub transitions: Vec<WorkflowTransition>,
    #[serde(default)]
    pub templates: Vec<TicketTemplate>,
    #[serde(default)]
    pub automations: Vec<AutomationRule>,
    #[serde(default)]
    pub sla_policies: Vec<SlaPolicy>,
    #[serde(default)]
    pub members: Vec<ProjectMember>,
    #[serde(default)]
    pub intake_forms: Vec<IntakeForm>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DevLink {
    pub id: String,
    pub ticket_id: String,
    pub provider: String,
    pub kind: String,
    pub external_id: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SlaStatusView {
    pub policy_name: String,
    #[serde(default)]
    pub remaining_response_mins: Option<i64>,
    #[serde(default)]
    pub remaining_resolution_mins: Option<i64>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub breached: bool,
}

fn default_plan_horizon() -> String {
    "short_term".to_owned()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketSummary {
    pub id: String,
    pub project_id: String,
    pub project_key: String,
    pub number: i64,
    pub key_text: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub description_md: String,
    pub state_id: String,
    pub priority: String,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub reporter: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub plan_id: Option<String>,
    #[serde(default)]
    pub plan_slug: Option<String>,
    #[serde(default)]
    pub plan_local_id: Option<String>,
    #[serde(default = "default_plan_horizon")]
    pub plan_horizon: String,
    #[serde(default)]
    pub goal_text: Option<String>,
    #[serde(default)]
    pub wave_index: Option<i64>,
    #[serde(default)]
    pub target_files_json: String,
    #[serde(default)]
    pub conflict_group: Option<String>,
    #[serde(default)]
    pub acceptance_json: String,
    #[serde(default)]
    pub close_reason: Option<String>,
    #[serde(default)]
    pub claimed_by: Option<String>,
    #[serde(default)]
    pub claim_agent_id: Option<String>,
    #[serde(default)]
    pub claim_branch: Option<String>,
    #[serde(default)]
    pub claimed_at: Option<String>,
    #[serde(default)]
    pub claim_expires_at: Option<String>,
    #[serde(default)]
    pub cycle_id: Option<String>,
    #[serde(default)]
    pub milestone_id: Option<String>,
    #[serde(default)]
    pub estimate_points: Option<f64>,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub original_estimate_minutes: Option<i64>,
    #[serde(default)]
    pub remaining_estimate_minutes: Option<i64>,
    #[serde(default)]
    pub security_level: String,
    #[serde(default)]
    pub board_rank: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub state_name: String,
    #[serde(default)]
    pub state_slug: String,
    #[serde(default)]
    pub state_category: String,
    #[serde(default)]
    pub state_color: String,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub subtask_total: i64,
    #[serde(default)]
    pub subtask_done: i64,
    #[serde(default)]
    pub comment_count: i64,
    #[serde(default)]
    pub watcher_count: i64,
    #[serde(default)]
    pub dev_links: Vec<DevLink>,
    #[serde(default)]
    pub sla_status: Option<SlaStatusView>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub id: String,
    pub ticket_id: String,
    pub text: String,
    pub done: i64,
    pub position: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReactionSummary {
    pub emoji: String,
    pub count: i64,
    #[serde(default)]
    pub users: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CommentView {
    pub id: String,
    pub ticket_id: String,
    pub author: String,
    pub body_md: String,
    #[serde(default)]
    pub edited: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub reactions: Vec<ReactionSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketLinkView {
    pub id: String,
    pub kind: String,
    pub direction: String,
    pub peer_id: String,
    pub peer_key: String,
    pub peer_title: String,
    pub peer_state_category: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub ticket_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub plan_id: Option<String>,
    #[serde(default)]
    pub kind: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    #[serde(default)]
    pub sha256: String,
    pub storage_backend: String,
    #[serde(default)]
    pub pinned: i64,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub expired_at: Option<String>,
    pub uploaded_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VerificationCheck {
    pub id: String,
    pub project_id: String,
    pub ticket_id: String,
    pub check_key: String,
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub config_json: String,
    #[serde(default)]
    pub required: i64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_run_at: Option<String>,
    #[serde(default)]
    pub last_actor: Option<String>,
    #[serde(default)]
    pub last_output_summary: Option<String>,
    #[serde(default)]
    pub last_artifact_id: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Worklog {
    pub id: String,
    pub ticket_id: String,
    pub author: String,
    pub minutes: i64,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub logged_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketVersionView {
    pub milestone_id: String,
    pub name: String,
    pub relation: String,
    #[serde(default)]
    pub bank_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub id: String,
    pub actor: String,
    pub action: String,
    #[serde(default)]
    pub detail_json: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketParentSummary {
    pub id: String,
    pub key_text: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketDetail {
    pub ticket: TicketSummary,
    #[serde(default)]
    pub parent: Option<TicketParentSummary>,
    #[serde(default)]
    pub subtasks: Vec<TicketSummary>,
    #[serde(default)]
    pub checklist: Vec<ChecklistItem>,
    #[serde(default)]
    pub checks: Vec<VerificationCheck>,
    #[serde(default)]
    pub comments: Vec<CommentView>,
    #[serde(default)]
    pub links: Vec<TicketLinkView>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub dev_links: Vec<DevLink>,
    #[serde(default)]
    pub worklogs: Vec<Worklog>,
    #[serde(default)]
    pub logged_minutes_total: i64,
    #[serde(default)]
    pub watchers: Vec<String>,
    #[serde(default)]
    pub versions: Vec<TicketVersionView>,
    #[serde(default)]
    pub custom_fields: Vec<CustomFieldValue>,
    #[serde(default)]
    pub activity: Vec<ActivityEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cycle {
    pub id: String,
    pub project_id: String,
    pub number: i64,
    pub name: String,
    #[serde(default)]
    pub goal: String,
    pub starts_at: String,
    pub ends_at: String,
    pub status: String,
    #[serde(default)]
    pub completed_points: f64,
    #[serde(default)]
    pub completed_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CycleWithMetrics {
    pub cycle: Cycle,
    pub total_count: i64,
    pub done_count: i64,
    pub total_points: f64,
    pub done_points: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Milestone {
    pub id: String,
    pub project_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default)]
    pub target_date: Option<String>,
    pub status: String,
    #[serde(default)]
    pub bank_cache: Option<String>,
    #[serde(default)]
    pub bank_repo: Option<String>,
    #[serde(default)]
    pub bank_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MilestoneWithMetrics {
    pub milestone: Milestone,
    pub total_tickets: i64,
    pub done_tickets: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotificationItem {
    pub id: String,
    pub recipient: String,
    #[serde(default)]
    pub ticket_key: Option<String>,
    pub kind: String,
    pub actor: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub read_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub owner: String,
    pub shared: i64,
    pub name: String,
    #[serde(default)]
    pub query: String,
    pub layout: String,
    pub group_by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanCheckRow {
    pub id: String,
    pub ticket_id: String,
    pub ticket_key: String,
    pub check_key: String,
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_run_at: Option<String>,
    #[serde(default)]
    pub last_actor: Option<String>,
    #[serde(default)]
    pub last_output_summary: Option<String>,
    #[serde(default)]
    pub last_artifact_id: Option<String>,
    #[serde(default)]
    pub config_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanMetrics {
    #[serde(default)]
    pub total_epics: usize,
    #[serde(default)]
    pub total_tasks: usize,
    #[serde(default)]
    pub done_tasks: usize,
    #[serde(default)]
    pub in_progress_tasks: usize,
    #[serde(default)]
    pub blocked_tasks: usize,
    #[serde(default)]
    pub ready_tasks: usize,
    #[serde(default)]
    pub active_claims: usize,
    #[serde(default)]
    pub waves_count: usize,
    #[serde(default)]
    pub max_parallelism: usize,
    #[serde(default)]
    pub checks_total: usize,
    #[serde(default)]
    pub checks_passed: usize,
    #[serde(default)]
    pub checks_failed: usize,
    #[serde(default)]
    pub artifacts_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanListItem {
    pub plan: TicketSummary,
    #[serde(default)]
    pub goal_checks: Vec<VerificationCheck>,
    #[serde(default)]
    pub metrics: PlanMetrics,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanLinkEdge {
    pub kind: String,
    pub source_id: String,
    pub source_key: String,
    #[serde(default)]
    pub source_category: String,
    pub target_id: String,
    pub target_key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WaveItem {
    pub ticket: TicketSummary,
    pub wave: i64,
    #[serde(default)]
    pub is_ready: bool,
    #[serde(default)]
    pub is_blocked: bool,
    #[serde(default)]
    pub is_claimed: bool,
    #[serde(default)]
    pub blockers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanWave {
    pub wave: i64,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub done: usize,
    #[serde(default)]
    pub running: usize,
    #[serde(default)]
    pub items: Vec<WaveItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanDetailResponse {
    pub plan: TicketSummary,
    #[serde(default)]
    pub goal_checks: Vec<VerificationCheck>,
    #[serde(default)]
    pub checks: Vec<PlanCheckRow>,
    #[serde(default)]
    pub milestones: Vec<Milestone>,
    #[serde(default)]
    pub epics: Vec<TicketSummary>,
    #[serde(default)]
    pub tasks: Vec<TicketSummary>,
    #[serde(default)]
    pub links: Vec<PlanLinkEdge>,
    #[serde(default)]
    pub waves: Vec<PlanWave>,
    #[serde(default)]
    pub artifacts: Vec<Attachment>,
    #[serde(default)]
    pub metrics: PlanMetrics,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ArtifactWithTicket {
    #[serde(flatten)]
    pub attachment: Attachment,
    #[serde(default)]
    pub ticket_key: String,
    #[serde(default)]
    pub ticket_title: String,
    #[serde(default)]
    pub ticket_kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentActiveClaim {
    pub ticket_key: String,
    pub ticket_title: String,
    pub project_key: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub claimed_at: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub target_files: Vec<String>,
    #[serde(default)]
    pub conflict_group: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentSummary {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub owner_sub: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub current_project_key: Option<String>,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub metadata: Value,
    #[serde(default)]
    pub active_claim: Option<AgentActiveClaim>,
    #[serde(default)]
    pub active_claims_count: i64,
    #[serde(default)]
    pub assigned_open_count: i64,
    #[serde(default)]
    pub in_progress_count: i64,
    #[serde(default)]
    pub todo_open_count: i64,
    #[serde(default)]
    pub gap_open_count: i64,
    #[serde(default)]
    pub completed_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentDetailResponse {
    pub agent: AgentSummary,
    #[serde(default)]
    pub claimed: Vec<TicketSummary>,
    #[serde(default)]
    pub assigned: Vec<TicketSummary>,
    #[serde(default)]
    pub completed_recent: Vec<TicketSummary>,
    #[serde(default)]
    pub recent_activity: Vec<ActivityEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectArtifactsResponse {
    #[serde(default)]
    pub items: Vec<ArtifactWithTicket>,
    #[serde(default)]
    pub stats: Value,
    #[serde(default)]
    pub storage_backend: String,
    #[serde(default)]
    pub default_retention_days: Option<i64>,
}

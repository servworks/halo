//! DTOs and actions for the `veco` (Git, Radicle & Forge) app matching upstream `veco` API contracts.

use halo_protocol::{ReadyzInfo, SshKeyItem};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoTab {
    #[default]
    Code,
    Commits,
    Graph,
    Treemap,
    Branches,
    Tags,
    Compare,
    Search,
    Issues,
    Patches,
    Releases,
    Wiki,
    Activity,
    Mirrors,
    Radicle,
    Settings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoDocument {
    pub label: String,
    pub path: String,
}

const DOCUMENTS: &[(&str, &[&str])] = &[
    ("README", &["readme"]),
    ("License", &["license", "licence", "copying"]),
    ("Changelog", &["changelog", "changes", "history"]),
    (
        "Acknowledgments",
        &["acknowledgments", "acknowledgements", "thanks", "credits"],
    ),
    ("Contributing", &["contributing"]),
    ("Code of conduct", &["code_of_conduct", "code-of-conduct"]),
    ("Security", &["security"]),
];

pub fn repo_documents(entries: &[TreeEntry]) -> Vec<RepoDocument> {
    let mut found = vec![None; DOCUMENTS.len()];
    for entry in entries.iter().filter(|e| e.kind != "tree") {
        let lower = entry.name.to_ascii_lowercase();
        let (stem, ext) = lower.rsplit_once('.').unwrap_or((&lower, ""));
        let Some(format) = [
            "md", "markdown", "mdown", "mkd", "", "txt", "rst", "html", "htm",
        ]
        .iter()
        .position(|v| *v == ext) else {
            continue;
        };
        for (i, (label, stems)) in DOCUMENTS.iter().enumerate() {
            if let Some(rank) = stems.iter().position(|v| *v == stem) {
                let key = (rank, format);
                if found[i].as_ref().is_none_or(|(old, _)| key < *old) {
                    found[i] = Some((
                        key,
                        RepoDocument {
                            label: (*label).to_owned(),
                            path: entry.path.clone(),
                        },
                    ));
                }
                break;
            }
        }
    }
    found.into_iter().flatten().map(|(_, doc)| doc).collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoTokenGrant {
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub write: bool,
    #[serde(default)]
    pub admin: bool,
}

impl RepoTokenGrant {
    pub fn short_label(&self) -> &'static str {
        if self.admin {
            "admin"
        } else if self.write {
            "rw"
        } else {
            "r"
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessTokenSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub repos: BTreeMap<String, RepoTokenGrant>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedPat {
    pub id: String,
    pub name: String,
    pub token: String,
    pub scopes: Vec<String>,
    #[serde(default)]
    pub repos: BTreeMap<String, RepoTokenGrant>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpgKeyItem {
    pub id: String,
    pub key_id: String,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitUserSummary {
    pub username: String,
    #[serde(default)]
    pub full_name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub radicle_did: Option<String>,
    #[serde(default)]
    pub mirror_namespace: Option<String>,
    #[serde(default)]
    pub gpg_keys: Vec<GpgKeyItem>,
    #[serde(default)]
    pub has_repo: bool,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgTeam {
    pub name: String,
    pub permission: String,
    #[serde(default)]
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitOrgSummary {
    pub name: String,
    #[serde(default)]
    pub full_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub mirror_namespace: Option<String>,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub teams: Vec<OrgTeam>,
    #[serde(default)]
    pub has_repo: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownHostEntry {
    pub host: String,
    pub key_type: String,
    pub fingerprint: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoCollaborator {
    pub username: String,
    pub permission: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchProtection {
    pub id: String,
    pub branch_pattern: String,
    #[serde(default)]
    pub block_force_push: bool,
    #[serde(default)]
    pub require_approvals: u32,
    #[serde(default)]
    pub require_ci: bool,
    #[serde(default)]
    pub require_signed_commits: bool,
    #[serde(default)]
    pub require_codeowners: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoLabel {
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoMilestone {
    pub title: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub due_on: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    pub name: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
    #[serde(default)]
    pub last_commit: Option<GitCommitItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookItem {
    #[serde(default)]
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub children: Vec<BookItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookFlatEntry {
    pub title: String,
    pub path: String,
    pub slug: String,
    #[serde(default)]
    pub depth: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookHeading {
    pub level: u8,
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookSearchHit {
    pub slug: String,
    pub title: String,
    pub path: String,
    pub snippet: String,
    #[serde(default)]
    pub heading_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBook {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub source_kind: String,
    pub manifest_path: String,
    pub src_dir: String,
    #[serde(default)]
    pub items: Vec<BookItem>,
    #[serde(default)]
    pub flat: Vec<BookFlatEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBookChapter {
    pub slug: String,
    pub title: String,
    pub path: String,
    pub html: String,
    #[serde(default)]
    pub headings: Vec<BookHeading>,
    #[serde(default)]
    pub breadcrumbs: Vec<String>,
    #[serde(default)]
    pub reading_mins: u32,
    #[serde(default)]
    pub word_count: u32,
    #[serde(default)]
    pub raw_markdown: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkdownPreviewReq {
    pub content: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub git_ref: Option<String>,
    #[serde(default)]
    pub current_dir: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkdownPreviewResp {
    pub html: String,
    #[serde(default)]
    pub headings: Vec<BookHeading>,
    #[serde(default)]
    pub word_count: u32,
    #[serde(default)]
    pub reading_mins: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagInfo {
    pub name: String,
    #[serde(default)]
    pub tag_oid: String,
    #[serde(default)]
    pub target_commit_oid: String,
    #[serde(default)]
    pub is_annotated: bool,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub tagger: String,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub signature: Option<CommitSignature>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTagReq {
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSignature {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default, alias = "format", alias = "type")]
    pub kind: String,
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub signer: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareResult {
    pub base: String,
    pub head: String,
    #[serde(default)]
    pub commits: Vec<GitCommitItem>,
    #[serde(default)]
    pub files: Vec<PatchFileDiff>,
    #[serde(default)]
    pub diff: String,
    #[serde(default)]
    pub total_additions: u32,
    #[serde(default)]
    pub total_deletions: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalIssueItem {
    pub repo: String,
    pub issue: GitIssue,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalPatchItem {
    pub repo: String,
    pub patch: GitPatch,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFolder {
    pub root: String,
    pub path: String,
    pub full_path: String,
    #[serde(default)]
    pub has_repo: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleGlobalStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub nid: Option<String>,
    #[serde(default)]
    pub node_online: bool,
    #[serde(default)]
    pub seeds: Vec<String>,
    #[serde(default)]
    pub seeding_policy: String,
    #[serde(default)]
    pub seeding_scope: String,
    #[serde(default)]
    pub external_addresses: Vec<String>,
    #[serde(default)]
    pub relay: String,
    #[serde(default)]
    pub onion_mode: String,
    #[serde(default)]
    pub i2p_mode: String,
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default)]
    pub connected_peers: usize,
    #[serde(default)]
    pub inbound_peers: usize,
    #[serde(default)]
    pub outbound_peers: usize,
    #[serde(default)]
    pub seeded_repos: usize,
    #[serde(default)]
    pub external_seeded_repos: usize,
    #[serde(default)]
    pub followed_peers: usize,
    #[serde(default)]
    pub storage_bytes: u64,
    #[serde(default)]
    pub max_storage_bytes: Option<u64>,
    #[serde(default)]
    pub routing_entries: usize,
    #[serde(default)]
    pub listen_addrs: Vec<String>,
    #[serde(default)]
    pub pinned_repos: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadiclePeerSessionView {
    pub nid: String,
    pub addr: String,
    pub link: String,
    pub state: String,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub since_secs: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleSeededRepoView {
    pub rid: String,
    pub kind: String,
    #[serde(default)]
    pub veco_path: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub delegates: Vec<String>,
    #[serde(default)]
    pub visibility: String,
    #[serde(default = "default_threshold_one")]
    pub threshold: usize,
    #[serde(default)]
    pub policy: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub remotes_count: usize,
    #[serde(default)]
    pub disk_bytes: u64,
    #[serde(default)]
    pub in_storage: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleFollowEntryView {
    pub nid: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub policy: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleNodeDetails {
    #[serde(default)]
    pub status: RadicleGlobalStatus,
    #[serde(default)]
    pub sessions: Vec<RadiclePeerSessionView>,
    #[serde(default)]
    pub repos: Vec<RadicleSeededRepoView>,
    #[serde(default)]
    pub following: Vec<RadicleFollowEntryView>,
    #[serde(default)]
    pub routing: Vec<RadicleRoutingEntryView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleRepoSeedStatusView {
    pub nid: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub addrs: Vec<String>,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub sync_status: String,
    #[serde(default)]
    pub synced_at: Option<u64>,
    #[serde(default)]
    pub synced_oid: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleRoutingEntryView {
    pub rid: String,
    #[serde(default)]
    pub seed_count: usize,
    #[serde(default)]
    pub seeds: Vec<String>,
    #[serde(default)]
    pub local: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleIdentityProposalView {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub timestamp: u64,
    #[serde(default = "default_threshold_one")]
    pub threshold: usize,
    #[serde(default)]
    pub delegates: Vec<String>,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub accept_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleThresholdReq {
    pub threshold: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleProposalActionReq {
    pub revision_id: String,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleImportExternalReq {
    pub target_path: String,
    #[serde(default)]
    pub private: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleRemoteView {
    pub id: String,
    #[serde(default)]
    pub did: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub delegate: bool,
    #[serde(default)]
    pub heads: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleExternalTreeEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub oid: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleExternalCommit {
    pub oid: String,
    #[serde(default)]
    pub short_oid: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub committed_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleExternalBlobView {
    pub path: String,
    #[serde(default)]
    pub rev: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub binary: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleHeartwoodCommentView {
    pub id: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub timestamp: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleHeartwoodIssueView {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub comments_count: usize,
    #[serde(default)]
    pub timestamp: u64,
    #[serde(default)]
    pub comments: Vec<RadicleHeartwoodCommentView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleHeartwoodReviewView {
    pub id: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub verdict: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub timestamp: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleHeartwoodRevisionView {
    pub id: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub oid: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub timestamp: u64,
    #[serde(default)]
    pub reviews: Vec<RadicleHeartwoodReviewView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleHeartwoodPatchView {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub revisions_count: usize,
    #[serde(default)]
    pub merges_count: usize,
    #[serde(default)]
    pub timestamp: u64,
    #[serde(default)]
    pub revisions: Vec<RadicleHeartwoodRevisionView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleExternalRepoDetail {
    pub rid: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub delegates: Vec<String>,
    #[serde(default = "default_threshold_one")]
    pub threshold: usize,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub seeding: usize,
    #[serde(default)]
    pub local_nid: Option<String>,
    #[serde(default)]
    pub git_http_url: String,
    #[serde(default)]
    pub veco_path: Option<String>,
    #[serde(default)]
    pub readme_path: Option<String>,
    #[serde(default)]
    pub readme_content: Option<String>,
    #[serde(default)]
    pub readme_html: Option<String>,
    #[serde(default)]
    pub remotes: Vec<RadicleRemoteView>,
    #[serde(default)]
    pub tree: Vec<RadicleExternalTreeEntry>,
    #[serde(default)]
    pub commits: Vec<RadicleExternalCommit>,
    #[serde(default)]
    pub issues: Vec<RadicleHeartwoodIssueView>,
    #[serde(default)]
    pub patches: Vec<RadicleHeartwoodPatchView>,
    #[serde(default)]
    pub seeds: Vec<RadicleRepoSeedStatusView>,
}

fn default_threshold_one() -> usize {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleSeedExternalReq {
    pub rid: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub fetch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleFetchExternalReq {
    pub rid: String,
    #[serde(default)]
    pub from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleConnectPeerReq {
    pub addr: String,
    #[serde(default)]
    pub persistent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadiclePeerNidReq {
    pub nid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleFollowPeerReq {
    pub nid: String,
    #[serde(default)]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LanguageShare {
    pub name: String,
    pub bytes: u64,
    pub percent: f64,
    #[serde(default)]
    pub color: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiCheck {
    #[serde(default)]
    pub commit: String,
    pub context: String,
    pub state: String,
    #[serde(default)]
    pub target_url: Option<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GitRepoSummary {
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub is_template: bool,
    #[serde(default)]
    pub is_root_repo: bool,
    pub owner: String,
    pub name: String,
    pub full_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub languages: Vec<LanguageShare>,
    #[serde(default)]
    pub branches: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub stars: u64,
    #[serde(default)]
    pub watchers: u64,
    #[serde(default)]
    pub forks: u64,
    #[serde(default)]
    pub patches_count: u64,
    #[serde(default)]
    pub issues_count: u64,
    #[serde(default)]
    pub releases_count: u64,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub watching: bool,
    #[serde(default)]
    pub mirrors_count: u32,
    #[serde(default)]
    pub mirrors: Vec<MirrorLink>,
    #[serde(default)]
    pub radicle_published: bool,
    #[serde(default)]
    pub radicle_rid: Option<String>,
    #[serde(default)]
    pub radicle_delegates: Vec<String>,
    #[serde(default)]
    pub radicle_last_sync: Option<String>,
    #[serde(default)]
    pub ci_statuses: Vec<CiCheck>,
    #[serde(default)]
    pub has_book: bool,
    #[serde(default)]
    pub collaborators: Vec<RepoCollaborator>,
    #[serde(default)]
    pub branch_protections: Vec<BranchProtection>,
    #[serde(default)]
    pub labels: Vec<RepoLabel>,
    #[serde(default)]
    pub milestones: Vec<RepoMilestone>,
    #[serde(default)]
    pub forked_from: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub oid: String,
    #[serde(default)]
    pub last_commit_sha: String,
    #[serde(default)]
    pub last_commit_msg: String,
    #[serde(default)]
    pub last_commit_at: String,
    #[serde(default)]
    pub last_author: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoTreeView {
    pub repo: String,
    pub git_ref: String,
    pub path: String,
    pub entries: Vec<TreeEntry>,
    #[serde(default)]
    pub latest_commit: Option<GitCommitItem>,
    #[serde(default)]
    pub readme_name: Option<String>,
    #[serde(default)]
    pub readme_html: Option<String>,
    #[serde(default)]
    pub documents: Vec<RepoDocument>,
}

pub fn merge_documents(docs: &mut Vec<RepoDocument>, dir: &str, nested: Vec<RepoDocument>) {
    for doc in nested {
        if doc.label == "README" && dir == ".github" {
            docs.retain(|d| d.label != "README");
        }
        if !docs.iter().any(|d| d.label == doc.label) {
            docs.push(doc);
        }
    }
    docs.sort_by_key(|doc| DOCUMENTS.iter().position(|(label, _)| *label == doc.label));
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBlobView {
    pub repo: String,
    pub git_ref: String,
    pub path: String,
    pub size: u64,
    pub is_binary: bool,
    #[serde(default)]
    pub raw_text: Option<String>,
    #[serde(default)]
    pub highlighted_html: Option<String>,
    #[serde(default)]
    pub markdown_html: Option<String>,
    #[serde(default)]
    pub last_commit: Option<GitCommitItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitItem {
    pub sha: String,
    #[serde(default)]
    pub short_sha: String,
    #[serde(default)]
    pub branch: String,
    pub message: String,
    #[serde(default)]
    pub body: String,
    pub author: String,
    pub date: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub signature: Option<CommitSignature>,
    #[serde(default)]
    pub files_changed: u32,
    #[serde(default)]
    pub additions: u32,
    #[serde(default)]
    pub deletions: u32,
    #[serde(default)]
    pub files: Vec<PatchFileDiff>,
    #[serde(default)]
    pub diff: Option<String>,
    #[serde(default)]
    pub parents: Vec<String>,
    #[serde(default)]
    pub change_id: Option<String>,
    #[serde(default)]
    pub change_id_prefix_len: Option<usize>,
    #[serde(default)]
    pub is_empty: bool,
    #[serde(default)]
    pub has_conflict: bool,
    #[serde(default)]
    pub divergent: bool,
    #[serde(default)]
    pub jj_conflicts: Vec<JjFileConflict>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjConflictTerm {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub is_binary: bool,
    #[serde(default)]
    pub absent: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjFileConflict {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub bases: Vec<JjConflictTerm>,
    #[serde(default)]
    pub adds: Vec<JjConflictTerm>,
    #[serde(default)]
    pub conflict_markers: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphRef {
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphCommitItem {
    pub sha: String,
    #[serde(default)]
    pub short_sha: String,
    pub message: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub parents: Vec<String>,
    #[serde(default)]
    pub refs: Vec<GraphRef>,
    #[serde(default)]
    pub change_id: Option<String>,
    #[serde(default)]
    pub change_id_prefix_len: Option<usize>,
    #[serde(default)]
    pub is_empty: bool,
    #[serde(default)]
    pub has_conflict: bool,
    #[serde(default)]
    pub divergent: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolItem {
    pub name: String,
    pub kind: String,
    pub line: usize,
    #[serde(default)]
    pub end_line: usize,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreemapNode {
    pub name: String,
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub children: Vec<TreemapNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreemapResponse {
    #[serde(default)]
    pub rev: String,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub root: TreemapNode,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyCount {
    pub date: String,
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PunchcardCell {
    pub day: u8,
    pub hour: u8,
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorStat {
    pub name: String,
    #[serde(default)]
    pub email: String,
    pub commits: u32,
    #[serde(default)]
    pub last_commit: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoPulse {
    #[serde(default)]
    pub daily: Vec<DailyCount>,
    #[serde(default)]
    pub weekly: Vec<u32>,
    #[serde(default)]
    pub punchcard: Vec<PunchcardCell>,
    #[serde(default)]
    pub authors: Vec<AuthorStat>,
    #[serde(default)]
    pub total_commits: u32,
    #[serde(default)]
    pub active_days: u32,
    #[serde(default)]
    pub current_streak: u32,
    #[serde(default)]
    pub longest_streak: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakeInputInfo {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub rev: String,
    #[serde(default)]
    pub last_modified: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakeInfo {
    #[serde(default)]
    pub has_flake_nix: bool,
    #[serde(default)]
    pub has_flake_lock: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub inputs: Vec<FlakeInputInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastRunSummary {
    pub id: String,
    pub status: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub ref_name: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub duration_secs: u64,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BankPinSummary {
    pub name: String,
    #[serde(default)]
    pub cache: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub store_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoEcosystemView {
    #[serde(default)]
    pub flake: Option<FlakeInfo>,
    #[serde(default)]
    pub cast_runs: Vec<CastRunSummary>,
    #[serde(default)]
    pub bank_pins: Vec<BankPinSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameLine {
    pub line_no: u32,
    pub sha: String,
    pub author: String,
    pub date: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueComment {
    pub id: String,
    pub author: String,
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub edited_at: Option<String>,
    #[serde(default)]
    pub reactions: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitIssue {
    #[serde(default)]
    pub id: String,
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    pub state: String,
    pub author: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub assignees: Vec<String>,
    #[serde(default)]
    pub milestone: Option<String>,
    #[serde(default)]
    pub close_reason: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub comments: Vec<IssueComment>,
    #[serde(default)]
    pub reactions: BTreeMap<String, Vec<String>>,
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchFileDiff {
    pub path: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    pub patch: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchReview {
    pub id: String,
    pub author: String,
    pub verdict: String,
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchRevision {
    pub id: String,
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub oid: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub timestamp: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchMergeability {
    pub mergeable: bool,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitPatch {
    #[serde(default)]
    pub id: String,
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    pub state: String,
    #[serde(default)]
    pub is_draft: bool,
    pub author: String,
    pub head_branch: String,
    pub base_branch: String,
    #[serde(default)]
    pub head_repo_uuid: Option<String>,
    #[serde(default)]
    pub head_repo_path: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub milestone: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub mergeable: bool,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub revisions: Vec<PatchRevision>,
    #[serde(default)]
    pub reviews: Vec<PatchReview>,
    #[serde(default)]
    pub comments: Vec<IssueComment>,
    #[serde(default)]
    pub reactions: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub checks: Vec<CiCheck>,
    #[serde(default)]
    pub files: Vec<PatchFileDiff>,
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub change_id: Option<String>,
    #[serde(default)]
    pub stack_id: Option<String>,
    #[serde(default)]
    pub stack_parent_change_id: Option<String>,
    #[serde(default)]
    pub divergent: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchReadinessItem {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub passed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchReadiness {
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub items: Vec<PatchReadinessItem>,
    #[serde(default)]
    pub require_codeowners: bool,
    #[serde(default)]
    pub codeowners_satisfied: bool,
    #[serde(default)]
    pub matched_codeowners: Vec<String>,
    #[serde(default)]
    pub missing_codeowners: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewerSuggestion {
    pub username: String,
    #[serde(default)]
    pub commit_count: u64,
    #[serde(default)]
    pub score: u64,
    #[serde(default)]
    pub is_codeowner: bool,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoTemplate {
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoTemplates {
    #[serde(default)]
    pub issue_templates: Vec<RepoTemplate>,
    #[serde(default)]
    pub patch_templates: Vec<RepoTemplate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactReq {
    #[serde(default)]
    pub comment_id: Option<String>,
    pub emoji: String,
    pub add: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsLockInfo {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub locked_at: String,
    #[serde(default)]
    pub owner: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsPointer {
    pub oid: String,
    pub size: u64,
}

/// Parses a Git LFS v1 pointer file, returning its SHA-256 OID and byte size.
pub fn parse_lfs_pointer(content: &str) -> Option<LfsPointer> {
    if content.len() > 1024 {
        return None;
    }
    let mut lines = content.lines().map(|l| l.trim_end_matches('\r'));
    if lines.next()? != "version https://git-lfs.github.com/spec/v1" {
        return None;
    }
    let mut oid: Option<String> = None;
    let mut size: Option<u64> = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("oid sha256:") {
            if rest.len() == 64 && rest.bytes().all(|b| b.is_ascii_hexdigit()) {
                oid = Some(rest.to_ascii_lowercase());
            } else {
                return None;
            }
        } else if let Some(rest) = line.strip_prefix("size ") {
            size = Some(rest.parse::<u64>().ok()?);
        } else if line.starts_with("ext-") && line.contains(' ') {
            continue;
        } else {
            return None;
        }
    }
    Some(LfsPointer {
        oid: oid?,
        size: size?,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterdiffResult {
    #[serde(default)]
    pub from_base_oid: String,
    #[serde(default)]
    pub from_head_oid: String,
    #[serde(default)]
    pub to_base_oid: String,
    #[serde(default)]
    pub to_head_oid: String,
    #[serde(default)]
    pub rebased_from_conflict: bool,
    #[serde(default)]
    pub files: Vec<PatchFileDiff>,
    #[serde(default)]
    pub total_additions: usize,
    #[serde(default)]
    pub total_deletions: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvologEntry {
    #[serde(default)]
    pub commit_oid: String,
    #[serde(default)]
    pub short_oid: String,
    #[serde(default)]
    pub change_id: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub operation_id: String,
    #[serde(default)]
    pub operation_description: String,
    #[serde(default)]
    pub is_empty: bool,
    #[serde(default)]
    pub has_conflict: bool,
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub predecessors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvologReport {
    #[serde(default)]
    pub change_id: String,
    #[serde(default)]
    pub divergent: bool,
    #[serde(default)]
    pub visible_commits: Vec<String>,
    #[serde(default)]
    pub entries: Vec<EvologEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjOpEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub short_id: String,
    #[serde(default)]
    pub parents: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub bookmarks: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjUndoReq {
    #[serde(default)]
    pub op_id: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjBookmarkDelta {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub from_oid: Option<String>,
    #[serde(default)]
    pub to_oid: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JjUndoReport {
    #[serde(default)]
    pub undone_op_id: String,
    #[serde(default)]
    pub restored_op_id: String,
    #[serde(default)]
    pub new_op_id: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub bookmark_changes: Vec<JjBookmarkDelta>,
    #[serde(default)]
    pub tag_changes: Vec<JjBookmarkDelta>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackSyncReq {
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub draft: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackRestackReq {
    #[serde(default)]
    pub stack_id: Option<String>,
    #[serde(default)]
    pub patch_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestackedPatch {
    #[serde(default)]
    pub patch_id: String,
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub head_branch: String,
    #[serde(default, alias = "old_oid")]
    pub old_head_oid: String,
    #[serde(default, alias = "new_oid")]
    pub new_head_oid: String,
    #[serde(default)]
    pub change_id: String,
    #[serde(default)]
    pub has_conflict: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackRestackReport {
    #[serde(default)]
    pub stack_id: String,
    #[serde(default)]
    pub restacked: Vec<RestackedPatch>,
    #[serde(default)]
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackMergeReq {
    #[serde(default)]
    pub stack_id: Option<String>,
    #[serde(default)]
    pub patch_id: Option<String>,
    #[serde(default)]
    pub strategy: Option<String>,
    #[serde(default)]
    pub delete_branches: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedStackItem {
    #[serde(default)]
    pub patch_id: String,
    #[serde(default)]
    pub number: u64,
    #[serde(default, alias = "merge_oid")]
    pub commit_oid: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackMergeReport {
    #[serde(default)]
    pub stack_id: String,
    #[serde(default)]
    pub merged: Vec<MergedStackItem>,
    #[serde(default)]
    pub stopped_at: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub download_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseLink {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub tag: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReleaseLinkReq {
    pub tag: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRelease {
    pub id: String,
    pub tag_name: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
    #[serde(default)]
    pub links: Vec<ReleaseLink>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiPage {
    pub slug: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub headings: Vec<BookHeading>,
    #[serde(default)]
    pub reading_mins: u32,
    #[serde(default)]
    pub word_count: u32,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorLink {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub url: String,
    pub mode: String,
    pub status: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub last_sync: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorProbeResult {
    pub remote_url: String,
    pub reachable: bool,
    #[serde(default)]
    pub latency_ms: u64,
    #[serde(default)]
    pub ref_count: u64,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleRepoState {
    pub publish: bool,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub rid: Option<String>,
    pub published: bool,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub delegates: Vec<String>,
    #[serde(default)]
    pub last_sync_at: Option<String>,
    #[serde(default)]
    pub seeds: Vec<String>,
    #[serde(default)]
    pub node_online: bool,
    #[serde(default)]
    pub issues_cob_count: u64,
    #[serde(default)]
    pub patches_cob_count: u64,
    #[serde(default = "default_threshold_one")]
    pub threshold: usize,
    #[serde(default)]
    pub repo_seeds: Vec<RadicleRepoSeedStatusView>,
    #[serde(default)]
    pub proposals: Vec<RadicleIdentityProposalView>,
    #[serde(default)]
    pub synced_seeds: usize,
    #[serde(default)]
    pub total_seeds: usize,
    #[serde(default = "default_true_rad")]
    pub in_storage: bool,
}

fn default_true_rad() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleReconcileReq {
    #[serde(default)]
    pub reinit_missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadicleDelegateReq {
    pub did: String,
    #[serde(default = "default_delegate_action")]
    pub action: String,
}

fn default_delegate_action() -> String {
    "add".to_owned()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoWebhook {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
    pub active: bool,
    #[serde(default)]
    pub last_status: Option<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookDelivery {
    pub id: String,
    #[serde(default)]
    pub webhook_id: String,
    #[serde(default)]
    pub event: String,
    #[serde(default)]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayWebhookReq {
    pub delivery_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashEntry {
    pub id: String,
    pub full_name: String,
    pub deleted_at: String,
    #[serde(default)]
    pub deleted_by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreTrashReq {
    #[serde(default)]
    pub to: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub repo: String,
    pub path: String,
    pub line_no: u32,
    pub snippet: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub commit_oid: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchOptions {
    pub query: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub commits: bool,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AclAuditEntry {
    pub at: String,
    pub actor: String,
    pub action: String,
    pub resource: String,
    pub allowed: bool,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclAuditFilter {
    #[serde(default)]
    pub principal: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub denied_only: bool,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AclPolicyResponse {
    #[serde(default)]
    pub policy: serde_json::Value,
    #[serde(default)]
    pub toml: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAclPolicyReq {
    pub toml: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclCheckReq {
    pub principal: String,
    pub action: String,
    pub path: String,
    #[serde(default)]
    pub ref_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclTraceStep {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclCheckDecision {
    pub allowed: bool,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub requirements: Vec<String>,
    #[serde(default)]
    pub trace: Vec<AclTraceStep>,
    #[serde(default)]
    pub effective_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub event_type: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub ref_name: String,
    #[serde(default)]
    pub commit_sha: String,
    #[serde(default)]
    pub timestamp: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorCheckItem {
    pub name: String,
    pub ok: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub ok: bool,
    #[serde(default)]
    pub checks: Vec<serde_json::Value>,
    #[serde(default)]
    pub stats: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VecoOverview {
    pub repos: Vec<GitRepoSummary>,
    pub orgs: Vec<GitOrgSummary>,
    pub users: Vec<GitUserSummary>,
    #[serde(default)]
    pub folders: Vec<GitFolder>,
    #[serde(default)]
    pub tokens: Vec<AccessTokenSummary>,
    pub trash: Vec<TrashEntry>,
    #[serde(default)]
    pub issues: Vec<GlobalIssueItem>,
    #[serde(default)]
    pub patches: Vec<GlobalPatchItem>,
    #[serde(default)]
    pub known_hosts: Vec<KnownHostEntry>,
    pub radicle_online: bool,
    #[serde(default)]
    pub radicle_status: RadicleGlobalStatus,
    pub readyz: ReadyzInfo,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateRepoReq {
    pub owner: String,
    pub name: String,
    #[serde(default)]
    pub container_path: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkRepoReq {
    #[serde(default)]
    pub dst: Option<String>,
    #[serde(default)]
    pub private: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerCiReq {
    #[serde(default)]
    pub git_ref: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTeamReq {
    pub name: String,
    #[serde(default = "default_write_perm")]
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMemberReq {
    pub username: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateUserReq {
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub is_admin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRepoReq {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub private: Option<bool>,
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub topics: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRepoReq {
    pub dst: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToggleBoolReq {
    pub value: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateFolderReq {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameFolderReq {
    pub src: String,
    pub dst: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateOrgReq {
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgMemberReq {
    pub username: String,
    #[serde(default = "default_member_role")]
    pub role: String,
}

fn default_member_role() -> String {
    "member".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateBranchReq {
    pub name: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveFileReq {
    pub branch: String,
    pub path: String,
    pub content: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteFileReq {
    pub branch: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateIssueReq {
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentIssueReq {
    pub id: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetStateReq {
    pub id: String,
    pub state: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateIssueMetaReq {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub add_labels: Vec<String>,
    #[serde(default)]
    pub remove_labels: Vec<String>,
    #[serde(default)]
    pub add_assignees: Vec<String>,
    #[serde(default)]
    pub remove_assignees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditIssueReq {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetMilestoneReq {
    pub id: String,
    #[serde(default)]
    pub milestone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPinReq {
    pub id: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetLockReq {
    pub id: String,
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditCommentReq {
    pub id: String,
    pub comment_id: String,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemIdReq {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferIssueReq {
    pub id: String,
    pub dst: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditPatchReq {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelItemReq {
    pub id: String,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePatchBranchReq {
    pub id: String,
    #[serde(default)]
    pub rebase: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelCiRunReq {
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerSearchOptions {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub reviewer: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub milestone: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePatchReq {
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub head_branch: String,
    pub base_branch: String,
    #[serde(default)]
    pub head_repo: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPatchReq {
    pub id: String,
    pub verdict: String,
    pub body: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePatchReq {
    pub id: String,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergePatchReq {
    pub id: String,
    #[serde(default = "default_merge_strategy")]
    pub strategy: String,
    #[serde(default)]
    pub delete_branch: bool,
}

fn default_merge_strategy() -> String {
    "merge".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReleaseReq {
    pub tag_name: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditReleaseReq {
    pub tag_name: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub draft: Option<bool>,
    #[serde(default)]
    pub prerelease: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveWikiReq {
    pub slug: String,
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertPatchReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitOpReq {
    pub rev: String,
    pub target_branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitOpResult {
    #[serde(default)]
    pub commit_oid: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub change_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadAttachmentReq {
    pub filename: String,
    pub content_base64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMeta {
    pub id: String,
    pub filename: String,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiHistoryCommit {
    pub oid: String,
    #[serde(default)]
    pub short_oid: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub authored_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiRevisionDiff {
    pub oid: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub files: Vec<PatchFileDiff>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiHistoryResponse {
    pub slug: String,
    #[serde(default)]
    pub commits: Vec<WikiHistoryCommit>,
    #[serde(default)]
    pub diff: Option<WikiRevisionDiff>,
}

/// Standard RFC 4648 base64 encoder.
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Maximum binary attachment size accepted by Halo and Veco (10 MiB).
pub const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;

/// Raster image MIME types permitted for inline rendering.
pub const SAFE_INLINE_IMAGE_MIMES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/bmp",
    "image/x-icon",
];

/// Returns true only for safe raster image MIME types allowed inline.
pub fn is_safe_inline_image_mime(ct: &str) -> bool {
    let base = ct
        .split(';')
        .next()
        .unwrap_or(ct)
        .trim()
        .to_ascii_lowercase();
    SAFE_INLINE_IMAGE_MIMES.contains(&base.as_str())
}

/// Infers a safe MIME type from a filename extension for attachment uploads.
pub fn guess_attachment_content_type(filename: &str) -> Option<String> {
    let ext = filename.rsplit_once('.')?.1.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain; charset=utf-8",
        "md" | "markdown" => "text/plain; charset=utf-8",
        "json" => "application/json",
        "csv" => "text/plain; charset=utf-8",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "tar" => "application/x-tar",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => return None,
    };
    Some(mime.to_owned())
}

/// Maps an untrusted attachment MIME type to a safe allowlisted Content-Type.
pub fn sanitize_attachment_content_type(ct: Option<&str>, filename: &str) -> String {
    let candidate = ct
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| guess_attachment_content_type(filename));
    let Some(raw) = candidate else {
        return "application/octet-stream".to_owned();
    };
    let base = raw
        .split(';')
        .next()
        .unwrap_or(&raw)
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif" | "image/bmp"
        | "image/x-icon" | "application/pdf" | "application/json" | "application/zip"
        | "application/gzip" | "application/x-tar" | "video/mp4" | "video/webm" => base,
        "text/plain" | "text/markdown" | "text/csv" => "text/plain; charset=utf-8".to_owned(),
        _ => "application/octet-stream".to_owned(),
    }
}

/// Formats a Markdown image or file link for an uploaded attachment.
pub fn attachment_markdown_snippet(att: &AttachmentMeta) -> String {
    let label = att.filename.replace(['[', ']'], "_");
    if is_safe_inline_image_mime(&att.content_type) {
        format!("![{label}]({})", att.url)
    } else {
        format!("[{label}]({})", att.url)
    }
}

/// Formats verified/unverified signature badge label, tone, and tooltip.
pub fn format_signature_badge(
    sig: Option<&CommitSignature>,
    verified_flag: bool,
    show_unsigned: bool,
) -> Option<(String, halo_protocol::StatusTone, String)> {
    let fmt_label = |kind: &str| -> Option<String> {
        match kind.trim().to_ascii_lowercase().as_str() {
            "" | "none" | "unsigned" => None,
            "pgp" | "gpg" | "openpgp" => Some("PGP".to_owned()),
            "ssh" | "sshsig" => Some("SSH".to_owned()),
            other => Some(other.to_ascii_uppercase()),
        }
    };
    match sig {
        Some(s) if s.verified || verified_flag => {
            let fmt = fmt_label(&s.kind);
            let label = match &fmt {
                Some(f) => format!("Verified ({f})"),
                None => "Verified".to_owned(),
            };
            let prefix = fmt.as_deref().unwrap_or("Signature");
            let tip = if !s.fingerprint.is_empty() && !s.signer.is_empty() {
                format!("{prefix} {} ({})", s.signer, s.fingerprint)
            } else if !s.fingerprint.is_empty() {
                format!("{prefix} ({})", s.fingerprint)
            } else if !s.key_id.is_empty() && !s.signer.is_empty() {
                format!("{prefix} {} (key {})", s.signer, s.key_id)
            } else if !s.key_id.is_empty() {
                format!("{prefix} key {}", s.key_id)
            } else if !s.signer.is_empty() {
                format!("Verified {prefix} signature by {}", s.signer)
            } else {
                format!("Verified {prefix} signature")
            };
            Some((label, halo_protocol::StatusTone::Ok, tip))
        }
        Some(s)
            if (!s.status.is_empty()
                && !matches!(s.status.to_ascii_lowercase().as_str(), "unsigned" | "none"))
                || fmt_label(&s.kind).is_some() =>
        {
            let fmt = fmt_label(&s.kind);
            let label = if !s.status.is_empty()
                && !matches!(s.status.to_ascii_lowercase().as_str(), "unsigned" | "none")
            {
                match &fmt {
                    Some(f) => format!("{} ({f})", s.status),
                    None => s.status.clone(),
                }
            } else {
                match &fmt {
                    Some(f) => format!("Unverified ({f})"),
                    None => "Unverified".to_owned(),
                }
            };
            let tip = if !s.reason.is_empty() {
                s.reason.clone()
            } else if !s.fingerprint.is_empty() {
                s.fingerprint.clone()
            } else {
                "Signature could not be verified".to_owned()
            };
            Some((label, halo_protocol::StatusTone::Warn, tip))
        }
        _ if verified_flag => Some((
            "Verified".to_owned(),
            halo_protocol::StatusTone::Ok,
            "Verified signature".to_owned(),
        )),
        _ if show_unsigned => Some((
            "Unsigned".to_owned(),
            halo_protocol::StatusTone::None,
            "Commit has no verified GPG/SSH signature".to_owned(),
        )),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveMirrorReq {
    #[serde(default)]
    pub name: String,
    pub url: String,
    pub direction: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeMirrorReq {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddWebhookReq {
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddDeployKeyReq {
    pub title: String,
    pub key: String,
    #[serde(default)]
    pub writable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePatReq {
    pub name: String,
    #[serde(default = "default_pat_scopes")]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub repos: BTreeMap<String, RepoTokenGrant>,
    #[serde(default)]
    pub expires_in_days: Option<u32>,
}

fn default_pat_scopes() -> Vec<String> {
    vec!["write".to_owned()]
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSettingsView {
    pub webhooks: Vec<RepoWebhook>,
    pub deploy_keys: Vec<SshKeyItem>,
    pub archived: bool,
    pub private: bool,
    pub default_branch: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub mirrors: Vec<MirrorLink>,
    #[serde(default)]
    pub radicle: RadicleRepoState,
    #[serde(default)]
    pub collaborators: Vec<RepoCollaborator>,
    #[serde(default)]
    pub branch_protections: Vec<BranchProtection>,
    #[serde(default)]
    pub labels: Vec<RepoLabel>,
    #[serde(default)]
    pub milestones: Vec<RepoMilestone>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollaboratorReq {
    pub username: String,
    #[serde(default = "default_write_perm")]
    pub permission: String,
}

fn default_write_perm() -> String {
    "write".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchProtectionReq {
    pub branch_pattern: String,
    #[serde(default)]
    pub block_force_push: bool,
    #[serde(default)]
    pub require_approvals: u32,
    #[serde(default)]
    pub require_ci: bool,
    #[serde(default)]
    pub require_signed_commits: bool,
    #[serde(default)]
    pub require_codeowners: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateLabelReq {
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateMilestoneReq {
    pub title: String,
    #[serde(default)]
    pub due_on: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateOrgReq {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub visibility: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateUserProfileReq {
    #[serde(default)]
    pub full_name: Option<String>,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub radicle_did: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddGpgKeyReq {
    pub key_id: String,
    #[serde(default)]
    pub public_key: String,
    #[serde(default)]
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorNamespaceReq {
    pub owner: String,
    pub namespace: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustHostkeyReq {
    pub host: String,
    pub key_type: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetRadicleReq {
    pub value: bool,
    #[serde(default)]
    pub scope: Option<String>,
}

/// Returns true for markup, documentation, stylesheet, and config/data formats.
pub fn is_markup_or_data_language(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "yaml"
            | "yml"
            | "json"
            | "toml"
            | "markdown"
            | "md"
            | "xml"
            | "ini"
            | "html"
            | "css"
            | "diff"
            | "tex"
            | "latex"
            | "typst"
            | "csv"
            | "text"
    )
}

/// Capped language group for sidebar display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LanguageGroup {
    pub items: Vec<LanguageShare>,
    pub other_percent: f64,
}

/// Splits languages into programming languages and markup/data formats, capped at `max_per_group` each.
pub fn partition_language_shares(
    langs: &[LanguageShare],
    max_per_group: usize,
) -> (LanguageGroup, LanguageGroup) {
    let build = |mut group: Vec<&LanguageShare>| -> LanguageGroup {
        group.retain(|l| l.bytes > 0);
        group.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        let total: u64 = group.iter().map(|l| l.bytes).sum();
        if total == 0 || max_per_group == 0 {
            return LanguageGroup::default();
        }
        let truncated = group.len() > max_per_group;
        let items: Vec<LanguageShare> = group
            .into_iter()
            .take(max_per_group)
            .map(|l| LanguageShare {
                name: l.name.clone(),
                bytes: l.bytes,
                percent: ((l.bytes as f64 / total as f64) * 1000.0).round() / 10.0,
                color: l.color.clone(),
            })
            .collect();
        let other_percent = if truncated {
            let shown: f64 = items.iter().map(|l| l.percent).sum();
            ((100.0 - shown).max(0.0) * 10.0).round() / 10.0
        } else {
            0.0
        };
        LanguageGroup {
            items,
            other_percent,
        }
    };

    let (markup, code): (Vec<&LanguageShare>, Vec<&LanguageShare>) = langs
        .iter()
        .partition(|l| is_markup_or_data_language(&l.name));
    (build(code), build(markup))
}

/// Picks the primary display language, preferring code unless markup/data is >= 90%.
pub fn primary_language_share(langs: &[LanguageShare]) -> Option<&LanguageShare> {
    let total: u64 = langs.iter().map(|l| l.bytes).sum();
    if total == 0 {
        return langs.first();
    }
    let top = langs
        .iter()
        .filter(|l| l.bytes > 0)
        .min_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)))?;
    if !is_markup_or_data_language(&top.name) {
        return Some(top);
    }
    if (top.bytes as u128) * 100 >= (total as u128) * 90 {
        return Some(top);
    }
    langs
        .iter()
        .filter(|l| l.bytes > 0 && !is_markup_or_data_language(&l.name))
        .min_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)))
        .or(Some(top))
}

/// Computes normalized percentage language shares from raw byte counts.
pub fn compute_language_shares(langs: &BTreeMap<String, u64>) -> Vec<LanguageShare> {
    let total: u64 = langs.values().sum();
    if total == 0 {
        return Vec::new();
    }
    let mut shares: Vec<LanguageShare> = langs
        .iter()
        .filter(|(_, bytes)| **bytes > 0)
        .map(|(name, bytes)| LanguageShare {
            name: name.clone(),
            bytes: *bytes,
            percent: ((*bytes as f64 / total as f64) * 1000.0).round() / 10.0,
            color: language_color(name).to_owned(),
        })
        .collect();
    shares.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    shares
}

pub fn language_color(lang: &str) -> &'static str {
    match lang.to_ascii_lowercase().as_str() {
        "fol" | "fol-lang" => "#b380ff",
        "rust" => "#dea584",
        "nix" => "#7e7eff",
        "zig" => "#ec915c",
        "typescript" => "#3178c6",
        "javascript" => "#f1e05a",
        "lua" => "#000080",
        "shell" | "bash" => "#89e051",
        "python" => "#3572a5",
        "go" => "#00add8",
        "c" => "#555555",
        "c++" | "cpp" => "#f34b7d",
        "toml" => "#9c4221",
        "yaml" => "#cb171e",
        "json" => "#292929",
        "sql" => "#e38c00",
        "css" => "#563d7c",
        "html" => "#e34c26",
        "xml" => "#0060ac",
        "markdown" => "#083fa1",
        "makefile" => "#427819",
        "dockerfile" => "#384d54",
        "java" => "#b07219",
        "kotlin" => "#a97bff",
        "swift" => "#f05138",
        "ruby" => "#701516",
        "scheme" => "#1e4aec",
        "nim" => "#ffc200",
        "lean" => "#4c566a",
        "assembly" => "#6e4c13",
        _ => "#6b7280",
    }
}

pub(crate) fn valid_uuid(uuid: &str) -> bool {
    uuid.len() == 36
        && uuid.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub(crate) fn immutable_target(uuid: &str, oid: &str) -> bool {
    valid_uuid(uuid) && oid.len() == 40 && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(name: &str, bytes: u64) -> LanguageShare {
        LanguageShare {
            name: name.to_owned(),
            bytes,
            percent: 0.0,
            color: language_color(name).to_owned(),
        }
    }

    #[test]
    fn partition_caps_code_and_markup_at_three_each() {
        let langs = vec![
            share("Rust", 500),
            share("Nix", 250),
            share("Shell", 150),
            share("Python", 60),
            share("Lua", 40),
            share("YAML", 400),
            share("Markdown", 300),
            share("TOML", 200),
            share("JSON", 70),
            share("HTML", 30),
        ];
        let (code, markup) = partition_language_shares(&langs, 3);
        assert_eq!(code.items.len(), 3);
        assert_eq!(code.items[0].name, "Rust");
        assert_eq!(code.items[0].percent, 50.0);
        assert_eq!(code.items[1].name, "Nix");
        assert_eq!(code.items[2].name, "Shell");
        assert_eq!(code.other_percent, 10.0);

        assert_eq!(markup.items.len(), 3);
        assert_eq!(markup.items[0].name, "YAML");
        assert_eq!(markup.items[0].percent, 40.0);
        assert_eq!(markup.items[1].name, "Markdown");
        assert_eq!(markup.items[2].name, "TOML");
        assert_eq!(markup.other_percent, 10.0);
    }

    #[test]
    fn primary_language_prefers_code_below_ninety_percent_markup() {
        let mixed = vec![share("YAML", 600), share("Rust", 400)];
        assert_eq!(primary_language_share(&mixed).unwrap().name, "Rust");

        let mostly_markup = vec![share("Markdown", 920), share("Shell", 80)];
        assert_eq!(
            primary_language_share(&mostly_markup).unwrap().name,
            "Markdown"
        );
    }

    #[test]
    fn phase2_jj_dtos_deserialize_with_defaults() {
        let interdiff: InterdiffResult = serde_json::from_value(serde_json::json!({
            "from_base_oid": "aaa",
            "from_head_oid": "bbb",
            "to_base_oid": "ccc",
            "to_head_oid": "ddd",
            "rebased_from_conflict": true,
            "files": [{
                "path": "src/lib.rs",
                "status": "modified",
                "additions": 3,
                "deletions": 1,
                "patch": "@@ -1 +1 @@\n-a\n+b"
            }],
            "total_additions": 3,
            "total_deletions": 1
        }))
        .unwrap();
        assert!(interdiff.rebased_from_conflict);
        assert_eq!(interdiff.files.len(), 1);
        assert_eq!(interdiff.total_additions, 3);

        let evolog: EvologReport = serde_json::from_value(serde_json::json!({
            "change_id": "kxyz1234",
            "divergent": true,
            "visible_commits": ["1111111", "2222222"],
            "entries": [{
                "commit_oid": "1111111",
                "short_oid": "1111111",
                "change_id": "kxyz1234",
                "subject": "feat: work",
                "author": "alice",
                "timestamp": "2026-04-01T00:00:00Z",
                "operation_id": "op1",
                "operation_description": "push",
                "is_empty": false,
                "has_conflict": true,
                "visible": true,
                "predecessors": ["0000000"]
            }]
        }))
        .unwrap();
        assert!(evolog.divergent);
        assert_eq!(evolog.visible_commits.len(), 2);
        assert!(evolog.entries[0].has_conflict);

        let undo: JjUndoReport = serde_json::from_value(serde_json::json!({
            "undone_op_id": "op2",
            "restored_op_id": "op1",
            "new_op_id": "op3",
            "dry_run": false,
            "bookmark_changes": [{
                "name": "main",
                "from_oid": "222",
                "to_oid": "111"
            }],
            "tag_changes": [{
                "name": "v1.0",
                "from_oid": "222",
                "to_oid": null
            }]
        }))
        .unwrap();
        assert!(!undo.dry_run);
        assert_eq!(undo.new_op_id.as_deref(), Some("op3"));
        assert_eq!(undo.bookmark_changes[0].name, "main");
        assert_eq!(undo.tag_changes[0].name, "v1.0");

        let restack: StackRestackReport = serde_json::from_value(serde_json::json!({
            "stack_id": "auth",
            "restacked": [{
                "patch_id": "p2",
                "number": 2,
                "head_branch": "auth/2",
                "old_head_oid": "111",
                "new_head_oid": "222",
                "change_id": "kxyz1234",
                "has_conflict": true
            }],
            "conflicts": ["p2"]
        }))
        .unwrap();
        assert_eq!(restack.stack_id, "auth");
        assert_eq!(restack.restacked.len(), 1);
        assert_eq!(restack.restacked[0].old_head_oid, "111");
        assert_eq!(restack.restacked[0].new_head_oid, "222");
        assert_eq!(restack.restacked[0].change_id, "kxyz1234");
        assert!(restack.restacked[0].has_conflict);

        let merge: StackMergeReport = serde_json::from_value(serde_json::json!({
            "stack_id": "auth",
            "merged": [{ "patch_id": "p1", "number": 1, "commit_oid": "def" }],
            "stopped_at": "p2",
            "reason": "checks pending"
        }))
        .unwrap();
        assert_eq!(merge.merged[0].commit_oid, "def");
        assert_eq!(merge.stopped_at.as_deref(), Some("p2"));

        let commit: GitCommitItem = serde_json::from_value(serde_json::json!({
            "sha": "abc",
            "message": "m",
            "author": "a",
            "date": "2026-04-01T00:00:00Z",
            "divergent": true,
            "jj_conflicts": [{
                "path": "src/main.rs",
                "bases": [{ "label": "base", "content": "old", "is_binary": false, "absent": false }],
                "adds": [
                    { "label": "side 1", "content": "left", "is_binary": false, "absent": false },
                    { "label": "side 2", "content": "right", "is_binary": false, "absent": false }
                ],
                "conflict_markers": "<<<<<<<\nleft\n=======\nright\n>>>>>>>"
            }]
        }))
        .unwrap();
        assert!(commit.divergent);
        assert_eq!(commit.jj_conflicts.len(), 1);
        assert_eq!(commit.jj_conflicts[0].adds.len(), 2);
    }

    #[test]
    fn phase3_dtos_deserialize_with_defaults() {
        let templates: RepoTemplates = serde_json::from_value(serde_json::json!({
            "issue_templates": [{
                "name": "Bug report",
                "about": "File a reproducible bug",
                "title": "bug: ",
                "labels": ["bug", "triage"],
                "body": "## Steps\n1. ",
                "path": ".veco/ISSUE_TEMPLATE/bug.md"
            }],
            "patch_templates": [{
                "name": "Standard patch",
                "about": "Default PR template",
                "title": "",
                "labels": ["needs-review"],
                "body": "## Summary\n",
                "path": ".veco/PATCH_TEMPLATE.md"
            }]
        }))
        .unwrap();
        assert_eq!(templates.issue_templates.len(), 1);
        assert_eq!(templates.issue_templates[0].labels, vec!["bug", "triage"]);
        assert_eq!(templates.patch_templates.len(), 1);
        assert_eq!(templates.patch_templates[0].name, "Standard patch");

        let lock: LfsLockInfo = serde_json::from_value(serde_json::json!({
            "id": "lk-1",
            "path": "assets/model.bin",
            "locked_at": "2026-04-01T12:00:00Z",
            "owner": "alice"
        }))
        .unwrap();
        assert_eq!(lock.owner, "alice");
        assert_eq!(lock.path, "assets/model.bin");

        let issue: GitIssue = serde_json::from_value(serde_json::json!({
            "id": "i1",
            "number": 7,
            "title": "Reaction check",
            "state": "open",
            "author": "alice",
            "created_at": "2026-04-01T00:00:00Z",
            "reactions": { "+1": ["alice", "bob"], "rocket": ["alice"] },
            "comments": [{
                "id": "c1",
                "author": "bob",
                "body": "nice",
                "created_at": "2026-04-01T01:00:00Z",
                "reactions": { "heart": ["alice"] }
            }]
        }))
        .unwrap();
        assert_eq!(issue.reactions.get("+1").unwrap(), &vec!["alice", "bob"]);
        assert_eq!(
            issue.comments[0].reactions.get("heart").unwrap(),
            &vec!["alice"]
        );

        let patch: GitPatch = serde_json::from_value(serde_json::json!({
            "id": "p1",
            "number": 12,
            "title": "Cross-fork feature",
            "state": "open",
            "author": "bob",
            "head_branch": "feat/x",
            "base_branch": "main",
            "head_repo_uuid": "0b4920a0-918e-4e31-b13b-2e188ce0112b",
            "head_repo_path": "bob/demo",
            "reactions": { "eyes": ["alice"] },
            "created_at": "2026-04-01T00:00:00Z"
        }))
        .unwrap();
        assert_eq!(patch.head_repo_path.as_deref(), Some("bob/demo"));
        assert_eq!(
            patch.head_repo_uuid.as_deref(),
            Some("0b4920a0-918e-4e31-b13b-2e188ce0112b")
        );
        assert_eq!(patch.reactions.get("eyes").unwrap(), &vec!["alice"]);

        let bp: BranchProtection = serde_json::from_value(serde_json::json!({
            "id": "r1",
            "branch_pattern": "main",
            "require_codeowners": true
        }))
        .unwrap();
        assert!(bp.require_codeowners);

        let readiness: PatchReadiness = serde_json::from_value(serde_json::json!({
            "ready": false,
            "require_codeowners": true,
            "codeowners_satisfied": false,
            "matched_codeowners": ["alice", "bob"],
            "missing_codeowners": ["bob"]
        }))
        .unwrap();
        assert!(readiness.require_codeowners);
        assert!(!readiness.codeowners_satisfied);
        assert_eq!(readiness.missing_codeowners, vec!["bob"]);

        let reviewer: ReviewerSuggestion = serde_json::from_value(serde_json::json!({
            "username": "alice",
            "commit_count": 4,
            "is_codeowner": true
        }))
        .unwrap();
        assert!(reviewer.is_codeowner);
    }

    #[test]
    fn parse_lfs_pointer_valid_and_invalid() {
        let oid = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";
        let valid =
            format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 12345\n");
        let ptr = parse_lfs_pointer(&valid).unwrap();
        assert_eq!(ptr.oid, oid);
        assert_eq!(ptr.size, 12345);

        let crlf_ext = format!(
            "version https://git-lfs.github.com/spec/v1\r\next-0-foo sha256:{oid}\r\noid sha256:{oid}\r\nsize 987654321\r\n"
        );
        let ptr2 = parse_lfs_pointer(&crlf_ext).unwrap();
        assert_eq!(ptr2.size, 987654321);

        assert!(parse_lfs_pointer("fn main() {}\n").is_none());
        assert!(
            parse_lfs_pointer(
                "version https://git-lfs.github.com/spec/v1\noid sha256:short\nsize 10\n"
            )
            .is_none()
        );
        assert!(
            parse_lfs_pointer(&format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\n"
            ))
            .is_none()
        );
        assert!(parse_lfs_pointer(&format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 10\nextra text\n")).is_none());
    }

    #[test]
    fn phase4_dtos_and_helpers_roundtrip() {
        let rev_req: RevertPatchReq = serde_json::from_str("{}").unwrap();
        assert!(rev_req.title.is_none());
        assert!(rev_req.draft.is_none());

        let cop: CommitOpResult = serde_json::from_value(serde_json::json!({
            "commit_oid": "abcdef1234567890",
            "branch": "main",
            "change_id": "kxyzz"
        }))
        .unwrap();
        assert_eq!(cop.commit_oid, "abcdef1234567890");
        assert_eq!(cop.branch, "main");
        assert_eq!(cop.change_id.as_deref(), Some("kxyzz"));

        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"hello world"), "aGVsbG8gd29ybGQ=");

        assert_eq!(
            guess_attachment_content_type("shot.PNG").as_deref(),
            Some("image/png")
        );
        assert_eq!(
            guess_attachment_content_type("spec.pdf").as_deref(),
            Some("application/pdf")
        );
        assert_eq!(guess_attachment_content_type("noext"), None);

        let img = AttachmentMeta {
            id: "a1".into(),
            filename: "diagram[1].png".into(),
            content_type: "image/png".into(),
            size: 120,
            sha256: "abc".into(),
            url: "/bff/v1/veco/repo/alice%2Fdemo/attachments/a1/diagram%5B1%5D.png".into(),
        };
        assert_eq!(
            attachment_markdown_snippet(&img),
            "![diagram_1_.png](/bff/v1/veco/repo/alice%2Fdemo/attachments/a1/diagram%5B1%5D.png)"
        );
        let doc = AttachmentMeta {
            content_type: "application/pdf".into(),
            filename: "notes.pdf".into(),
            url: "/bff/v1/veco/repo/alice%2Fdemo/attachments/a2/notes.pdf".into(),
            ..Default::default()
        };
        assert_eq!(
            attachment_markdown_snippet(&doc),
            "[notes.pdf](/bff/v1/veco/repo/alice%2Fdemo/attachments/a2/notes.pdf)"
        );

        let wh: WikiHistoryResponse = serde_json::from_value(serde_json::json!({
            "slug": "guide/setup",
            "commits": [{
                "oid": "111122223333",
                "short_oid": "1111222",
                "subject": "update wiki page setup",
                "author_name": "alice",
                "authored_at": "2026-04-01T10:00:00Z"
            }],
            "diff": {
                "oid": "111122223333",
                "subject": "update wiki page setup",
                "files": [{
                    "path": "guide/setup.md",
                    "status": "modified",
                    "additions": 2,
                    "deletions": 1,
                    "patch": "@@ -1 +1,2 @@\n-old\n+new\n+line"
                }]
            }
        }))
        .unwrap();
        assert_eq!(wh.slug, "guide/setup");
        assert_eq!(wh.commits.len(), 1);
        assert_eq!(wh.diff.unwrap().files[0].additions, 2);

        let tag: TagInfo = serde_json::from_value(serde_json::json!({
            "name": "v1.0.0",
            "is_annotated": true,
            "verified": true,
            "signature": {
                "verified": true,
                "format": "pgp",
                "signer": "alice",
                "fingerprint": "ABCD1234"
            }
        }))
        .unwrap();
        assert!(tag.verified);
        let badge = format_signature_badge(tag.signature.as_ref(), tag.verified, false).unwrap();
        assert_eq!(badge.0, "Verified (PGP)");
        assert_eq!(badge.1, halo_protocol::StatusTone::Ok);

        let ssh_sig = CommitSignature {
            verified: true,
            kind: "ssh".into(),
            signer: "bob".into(),
            ..Default::default()
        };
        let ssh_badge = format_signature_badge(Some(&ssh_sig), true, true).unwrap();
        assert_eq!(ssh_badge.0, "Verified (SSH)");
        assert!(ssh_badge.2.contains("bob"));
        assert!(format_signature_badge(None, false, false).is_none());
        assert_eq!(
            format_signature_badge(None, false, true).unwrap().0,
            "Unsigned"
        );

        let none_sig = CommitSignature {
            status: "unsigned".into(),
            verified: false,
            kind: "none".into(),
            ..Default::default()
        };
        assert!(format_signature_badge(Some(&none_sig), false, false).is_none());
        assert_eq!(
            format_signature_badge(Some(&none_sig), false, true)
                .unwrap()
                .0,
            "Unsigned"
        );

        assert_eq!(guess_attachment_content_type("vector.svg"), None);
        assert_eq!(
            sanitize_attachment_content_type(Some("image/svg+xml"), "x.svg"),
            "application/octet-stream"
        );
        assert_eq!(
            sanitize_attachment_content_type(Some("text/html; charset=utf-8"), "x.html"),
            "application/octet-stream"
        );
        assert_eq!(
            sanitize_attachment_content_type(Some("image/png"), "x.png"),
            "image/png"
        );
        let svg_att = AttachmentMeta {
            filename: "icon.svg".into(),
            content_type: "image/svg+xml".into(),
            url: "/bff/v1/veco/repo/alice%2Fdemo/attachments/a3/icon.svg".into(),
            ..Default::default()
        };
        assert_eq!(
            attachment_markdown_snippet(&svg_att),
            "[icon.svg](/bff/v1/veco/repo/alice%2Fdemo/attachments/a3/icon.svg)"
        );
    }
}

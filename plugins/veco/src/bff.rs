//! Veco BFF plugin: Unix-socket/HTTP client matching upstream `veco` API, Markdown sanitization, and syntect highlighting.

mod workspace;

use crate::highlight::{highlight_code, html_escape};
pub use crate::markdown::render_markdown_safe;
use crate::markdown::{
    MarkdownRenderCtx, normalize_relative_path, parse_include_directive, render_markdown_rich,
    slice_included_lines,
};
use crate::protocol::{
    AccessTokenSummary, AclAuditEntry, AclAuditFilter, AclCheckDecision, AclCheckReq,
    AclPolicyResponse, AclTraceStep, AddDeployKeyReq, AddGpgKeyReq, AddWebhookReq, AttachmentMeta,
    BankPinSummary, BlameLine, BookFlatEntry, BookItem, BookSearchHit, BranchInfo,
    BranchProtection, BranchProtectionReq, CancelCiRunReq, CastRunSummary, CiCheck,
    CollaboratorReq, CommentIssueReq, CommitOpReq, CommitOpResult, CommitSignature, CompareResult,
    CreateBranchReq, CreateFolderReq, CreateIssueReq, CreateLabelReq, CreateMilestoneReq,
    CreateOrgReq, CreatePatReq, CreatePatchReq, CreateReleaseLinkReq, CreateReleaseReq,
    CreateRepoReq, CreateTagReq, CreateTeamReq, CreateUserReq, CreatedPat, DailyCount,
    DeleteFileReq, DoctorReport, EditCommentReq, EditIssueReq, EditPatchReq, EditReleaseReq,
    EvologEntry, EvologReport, FlakeInfo, FlakeInputInfo, ForkRepoReq, GitCommitItem, GitFolder,
    GitIssue, GitOrgSummary, GitPatch, GitRelease, GitRepoSummary, GitUserSummary, GlobalIssueItem,
    GlobalPatchItem, GpgKeyItem, GraphCommitItem, GraphRef, InterdiffResult, IssueComment,
    ItemIdReq, JjBookmarkDelta, JjConflictTerm, JjFileConflict, JjOpEntry, JjUndoReport, JjUndoReq,
    KnownHostEntry, LabelItemReq, LfsLockInfo, MarkdownPreviewReq, MarkdownPreviewResp,
    MergePatchReq, MirrorLink, MirrorNamespaceReq, MirrorProbeResult, MoveRepoReq, OrgMemberReq,
    OrgTeam, PatchFileDiff, PatchMergeability, PatchReadiness, PatchReadinessItem, PatchReview,
    PatchRevision, ProbeMirrorReq, RadicleConnectPeerReq, RadicleDelegateReq,
    RadicleExternalBlobView, RadicleExternalCommit, RadicleExternalRepoDetail,
    RadicleExternalTreeEntry, RadicleFetchExternalReq, RadicleFollowPeerReq, RadicleGlobalStatus,
    RadicleHeartwoodCommentView, RadicleHeartwoodIssueView, RadicleHeartwoodPatchView,
    RadicleHeartwoodReviewView, RadicleHeartwoodRevisionView, RadicleImportExternalReq,
    RadicleNodeDetails, RadiclePeerNidReq, RadicleProposalActionReq, RadicleReconcileReq,
    RadicleRemoteView, RadicleRepoSeedStatusView, RadicleRepoState, RadicleRoutingEntryView,
    RadicleSeedExternalReq, RadicleSeededRepoView, RadicleThresholdReq, ReactReq, ReleaseAsset,
    ReleaseLink, RenameFolderReq, ReplayWebhookReq, RepoBlobView, RepoBook, RepoBookChapter,
    RepoCollaborator, RepoEcosystemView, RepoLabel, RepoMilestone, RepoPulse, RepoSettingsView,
    RepoTemplate, RepoTemplates, RepoTreeView, RepoWebhook, RestoreTrashReq, RevertPatchReq,
    ReviewPatchReq, ReviewerSuggestion, SaveFileReq, SaveMirrorReq, SaveWikiReq, SearchHit,
    SearchOptions, SetLockReq, SetMilestoneReq, SetPinReq, SetRadicleReq, SetStateReq,
    StackMergeReport, StackMergeReq, StackRestackReport, StackRestackReq, StackSyncReq, SymbolItem,
    TagInfo, TeamMemberReq, ToggleBoolReq, TrackerSearchOptions, TransferIssueReq, TrashEntry,
    TreeEntry, TreemapResponse, TriggerCiReq, TrustHostkeyReq, UpdateAclPolicyReq,
    UpdateIssueMetaReq, UpdateOrgReq, UpdatePatchBranchReq, UpdatePatchReq, UpdateRepoReq,
    UpdateUserProfileReq, UploadAttachmentReq, VecoOverview, WebhookDelivery, WikiHistoryCommit,
    WikiHistoryResponse, WikiPage, WikiRevisionDiff, compute_language_shares,
    is_safe_inline_image_mime, sanitize_attachment_content_type,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header as axum_header},
    response::{
        IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::{delete, get, post},
};
use bytes::Bytes;
use futures_core::Stream;
use futures_util::stream::{self, StreamExt};
use halo_core::format::{epoch_to_iso, validate_namespace_path};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    env_cred_or_path, env_path, env_str,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, ReadyzInfo, SshKeyItem, UiError,
    routes::{decode_percent, encode_path_segments, encode_repo_id, encode_segment},
};
use http_body_util::{BodyExt, Full};
use hyper::{Request, header};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::convert::Infallible;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::sync::mpsc;

/// Highlights source code into `.hl-*` spans based on filename extension.
pub fn highlight_code_html(filename: &str, code: &str) -> String {
    if code.len() > 256 * 1024 {
        return format!("<pre><code>{}</code></pre>", html_escape(code));
    }
    format!("<pre><code>{}</code></pre>", highlight_code(code, filename))
}

#[derive(Debug, Clone)]
pub struct VecoPluginConfig {
    pub socket_path: Option<PathBuf>,
    pub http_url: Option<String>,
    pub token_file: Option<PathBuf>,
    pub proxy_secret_file: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub admin_user: String,
    pub admin_group: String,
    pub cache_ttl_secs: u64,
}

impl Default for VecoPluginConfig {
    fn default() -> Self {
        Self {
            socket_path: Some(PathBuf::from("/var/lib/veco/veco.sock")),
            http_url: None,
            token_file: None,
            proxy_secret_file: None,
            state_dir: None,
            admin_user: "bresilla".to_owned(),
            admin_group: "veco_admin".to_owned(),
            cache_ttl_secs: 30,
        }
    }
}

impl VecoPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(p) = env_path("VECO_SOCKET") {
            cfg.socket_path = Some(p);
        }
        cfg.http_url = env_str("VECO_URL");
        cfg.token_file = env_cred_or_path("VECO_TOKEN_FILE", "veco-token");
        cfg.proxy_secret_file = env_cred_or_path("HALO_PROXY_SECRET_FILE", "proxy-secret");
        cfg.state_dir = env_path("VECO_STATE_DIR");
        if let Some(u) = env_str("VECO_ADMIN_USER") {
            cfg.admin_user = u;
        }
        if let Some(g) = env_str("VECO_ADMIN_GROUP") {
            cfg.admin_group = g;
        }
        if let Some(v) = env_str("HALO_CACHE_TTL_SECS")
            && let Ok(secs) = v.parse::<u64>()
        {
            cfg.cache_ttl_secs = secs;
        }
        cfg
    }
}

pub struct VecoPlugin {
    backend: Arc<VecoBackend>,
}

impl VecoPlugin {
    pub fn new(cfg: VecoPluginConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let cache = BffCache::new(Duration::from_secs(cfg.cache_ttl_secs.max(1)), 512);
        let backend = VecoBackend::new_with_admin(
            http,
            cfg.socket_path,
            cfg.http_url,
            TokenFileLoader::new(cfg.token_file),
            TokenFileLoader::new(cfg.proxy_secret_file),
            cfg.state_dir,
            cfg.admin_user,
            cfg.admin_group,
            cache,
        );
        Self {
            backend: Arc::new(backend),
        }
    }

    pub fn from_env() -> Self {
        Self::new(VecoPluginConfig::from_env())
    }

    pub fn backend(&self) -> &VecoBackend {
        &self.backend
    }
}

struct VecoRouteState {
    host: Arc<BffHost>,
    backend: Arc<VecoBackend>,
}

impl HaloBffPlugin for VecoPlugin {
    fn id(&self) -> &'static str {
        "veco"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let warm_backend = Arc::clone(&self.backend);
        if !host.mode_is_fixture {
            tokio::spawn(async move {
                let _ = warm_backend.overview(&Identity::default()).await;
            });
        }
        let state = Arc::new(VecoRouteState {
            host,
            backend: Arc::clone(&self.backend),
        });
        Ok(Router::new()
            .route("/r/{uuid}/blob/{oid}/{*path}", get(workspace::permalink))
            .route(
                "/bff/v1/veco/work/workspace/link-gate",
                post(workspace::link_gate),
            )
            .route(
                "/bff/v1/veco/work/{*path}",
                get(workspace::handle)
                    .post(workspace::handle)
                    .patch(workspace::handle)
                    .delete(workspace::handle),
            )
            .route("/bff/v1/veco/overview", get(veco_overview))
            .route("/bff/v1/veco/events", get(veco_events_sse))
            .route("/bff/v1/veco/repos", post(veco_create_repo))
            .route("/bff/v1/veco/users", post(veco_create_user))
            .route("/bff/v1/veco/users/{username}", delete(veco_delete_user))
            .route(
                "/bff/v1/veco/folders",
                post(veco_create_folder).delete(veco_delete_folder),
            )
            .route("/bff/v1/veco/folders/rename", post(veco_rename_folder))
            .route("/bff/v1/veco/orgs", post(veco_create_org))
            .route("/bff/v1/veco/orgs/{org}", delete(veco_delete_org))
            .route("/bff/v1/veco/orgs/{org}/settings", post(veco_update_org))
            .route("/bff/v1/veco/orgs/{org}/members", post(veco_add_org_member))
            .route(
                "/bff/v1/veco/orgs/{org}/members/{user}",
                delete(veco_remove_org_member),
            )
            .route("/bff/v1/veco/orgs/{org}/teams", post(veco_create_team))
            .route(
                "/bff/v1/veco/orgs/{org}/teams/{team}",
                delete(veco_delete_team),
            )
            .route(
                "/bff/v1/veco/orgs/{org}/teams/{team}/members",
                post(veco_add_team_member),
            )
            .route(
                "/bff/v1/veco/orgs/{org}/teams/{team}/members/{user}",
                delete(veco_remove_team_member),
            )
            .route("/bff/v1/veco/repo/{repo}/summary", get(veco_repo_summary))
            .route("/bff/v1/veco/repo/{repo}/star", post(veco_toggle_star))
            .route("/bff/v1/veco/repo/{repo}/watch", post(veco_toggle_watch))
            .route("/bff/v1/veco/repo/{repo}/fork", post(veco_fork_repo))
            .route("/bff/v1/veco/repo/{repo}/forks", get(veco_repo_forks))
            .route(
                "/bff/v1/veco/repo/{repo}/templates",
                get(veco_repo_templates),
            )
            .route("/bff/v1/veco/repo/{repo}/lfs/locks", get(veco_lfs_locks))
            .route(
                "/bff/v1/veco/repo/{repo}/lfs/download",
                get(veco_lfs_download),
            )
            .route("/bff/v1/veco/repo/{repo}/sync-fork", post(veco_sync_fork))
            .route("/bff/v1/veco/repo/{repo}/move", post(veco_move_repo))
            .route("/bff/v1/veco/repo/{repo}/trash", post(veco_trash_repo))
            .route("/bff/v1/veco/repo/{repo}/tree", get(veco_tree))
            .route("/bff/v1/veco/repo/{repo}/files", get(veco_files_list))
            .route("/bff/v1/veco/repo/{repo}/blob", get(veco_blob))
            .route("/bff/v1/veco/repo/{repo}/raw", get(veco_raw_file))
            .route("/bff/v1/veco/repo/{repo}/rss", get(veco_rss))
            .route("/bff/v1/veco/repo/{repo}/badge/{kind}", get(veco_badge_svg))
            .route("/bff/v1/veco/repo/{repo}/book", get(veco_book))
            .route(
                "/bff/v1/veco/repo/{repo}/book/chapter",
                get(veco_book_chapter),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/book/search",
                get(veco_book_search),
            )
            .route("/bff/v1/veco/repo/{repo}/graph", get(veco_graph))
            .route("/bff/v1/veco/repo/{repo}/symbols", get(veco_symbols))
            .route("/bff/v1/veco/repo/{repo}/treemap", get(veco_treemap))
            .route("/bff/v1/veco/repo/{repo}/pulse", get(veco_pulse))
            .route("/bff/v1/veco/repo/{repo}/ecosystem", get(veco_ecosystem))
            .route("/bff/v1/veco/activity/heatmap", get(veco_activity_heatmap))
            .route("/bff/v1/veco/markdown/preview", post(veco_markdown_preview))
            .route("/bff/v1/veco/repo/{repo}/compare", get(veco_compare))
            .route("/bff/v1/veco/repo/{repo}/diff", get(veco_diff))
            .route("/bff/v1/veco/repo/{repo}/interdiff", get(veco_interdiff))
            .route("/bff/v1/veco/repo/{repo}/jj/evolog", get(veco_jj_evolog))
            .route(
                "/bff/v1/veco/repo/{repo}/jj/conflicts",
                get(veco_jj_conflicts),
            )
            .route("/bff/v1/veco/repo/{repo}/jj/ops", get(veco_jj_ops))
            .route("/bff/v1/veco/repo/{repo}/jj/undo", post(veco_jj_undo))
            .route("/bff/v1/veco/repo/{repo}/ci/trigger", post(veco_trigger_ci))
            .route("/bff/v1/veco/repo/{repo}/ci/runs", get(veco_ci_runs))
            .route(
                "/bff/v1/veco/repo/{repo}/ci/runs/cancel",
                post(veco_cancel_ci_run),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/file",
                post(veco_save_file).delete(veco_delete_file),
            )
            .route("/bff/v1/veco/repo/{repo}/archive", get(veco_archive))
            .route(
                "/bff/v1/veco/repo/{repo}/branches",
                get(veco_branches).post(veco_create_branch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/branches/{branch}",
                delete(veco_delete_branch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/tags",
                get(veco_tags).post(veco_create_tag),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/tags/{tag}",
                delete(veco_delete_tag),
            )
            .route("/bff/v1/veco/repo/{repo}/commits", get(veco_commits))
            .route(
                "/bff/v1/veco/repo/{repo}/commit/cherry-pick",
                post(veco_commit_cherry_pick),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/commit/revert",
                post(veco_commit_revert),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/commit/{sha}",
                get(veco_commit_detail),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/attachments",
                post(veco_upload_attachment).layer(DefaultBodyLimit::max(15 * 1024 * 1024)),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/attachments/{id}/{filename}",
                get(veco_get_attachment),
            )
            .route("/bff/v1/veco/repo/{repo}/blame", get(veco_blame))
            .route(
                "/bff/v1/veco/repo/{repo}/issues",
                get(veco_issues).post(veco_create_issue),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/comment",
                post(veco_comment_issue),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/state",
                post(veco_set_issue_state),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/meta",
                post(veco_update_issue_meta),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/edit",
                post(veco_edit_issue),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/milestone",
                post(veco_set_issue_milestone),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/pin",
                post(veco_set_issue_pin),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/lock",
                post(veco_set_issue_lock),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/comment/edit",
                post(veco_edit_issue_comment),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/delete",
                post(veco_delete_issue),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/transfer",
                post(veco_transfer_issue),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/issues/{id}/react",
                post(veco_react_issue),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches",
                get(veco_patches).post(veco_create_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/{id}/react",
                post(veco_react_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/{id}/readiness",
                get(veco_patch_readiness),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/{id}/suggested-reviewers",
                get(veco_patch_suggested_reviewers),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/mergeable",
                get(veco_patch_mergeable),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/diff",
                get(veco_patch_diff),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/{id}/interdiff",
                get(veco_patch_interdiff),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/{id}/revert",
                post(veco_revert_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/stack/sync",
                post(veco_patch_stack_sync),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/stack/restack",
                post(veco_patch_stack_restack),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/stack/merge",
                post(veco_patch_stack_merge),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/update",
                post(veco_update_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/edit",
                post(veco_edit_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/label",
                post(veco_label_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/milestone",
                post(veco_set_patch_milestone),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/lock",
                post(veco_set_patch_lock),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/comment/edit",
                post(veco_edit_patch_comment),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/update-branch",
                post(veco_update_patch_branch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/review",
                post(veco_review_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/merge",
                post(veco_merge_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/patches/state",
                post(veco_set_patch_state),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases",
                get(veco_releases).post(veco_create_release),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases/edit",
                post(veco_edit_release),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases/links",
                get(veco_release_links)
                    .post(veco_create_release_link)
                    .delete(veco_delete_release_link),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases/{tag}",
                delete(veco_delete_release),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases/{tag}/assets",
                post(veco_upload_release_asset),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases/{tag}/assets/{name}",
                get(veco_download_release_asset),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/wiki",
                get(veco_wiki).post(veco_save_wiki),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/wiki/history",
                get(veco_wiki_history),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/wiki/{slug}",
                delete(veco_delete_wiki),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/mirrors",
                get(veco_mirrors).post(veco_save_mirror),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/mirrors/probe",
                post(veco_probe_mirror),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/mirrors/sync",
                post(veco_sync_mirror),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/mirrors/{id}",
                delete(veco_delete_mirror),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/radicle",
                get(veco_radicle).post(veco_set_radicle),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/radicle/sync",
                post(veco_radicle_sync),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/radicle/delegates",
                post(veco_radicle_delegates),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/radicle/threshold",
                post(veco_radicle_threshold),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/radicle/proposals",
                post(veco_radicle_proposals),
            )
            .route("/bff/v1/veco/radicle/node", get(veco_radicle_node))
            .route("/bff/v1/veco/radicle/routing", get(veco_radicle_routing))
            .route("/bff/v1/veco/radicle/debug", get(veco_radicle_debug))
            .route(
                "/bff/v1/veco/radicle/repos/{rid}",
                get(veco_radicle_external_repo),
            )
            .route(
                "/bff/v1/veco/radicle/repos/{rid}/tree",
                get(veco_radicle_external_tree),
            )
            .route(
                "/bff/v1/veco/radicle/repos/{rid}/blob",
                get(veco_radicle_external_blob),
            )
            .route(
                "/bff/v1/veco/radicle/repos/{rid}/import",
                post(veco_radicle_import_external),
            )
            .route(
                "/bff/v1/veco/radicle/seed",
                post(veco_radicle_seed_external),
            )
            .route(
                "/bff/v1/veco/radicle/seed/{rid}",
                delete(veco_radicle_unseed_external),
            )
            .route("/bff/v1/veco/radicle/fetch", post(veco_radicle_fetch_rid))
            .route(
                "/bff/v1/veco/radicle/reconcile",
                post(veco_radicle_reconcile),
            )
            .route(
                "/bff/v1/veco/radicle/connect",
                post(veco_radicle_connect_peer),
            )
            .route(
                "/bff/v1/veco/radicle/disconnect",
                post(veco_radicle_disconnect_peer),
            )
            .route(
                "/bff/v1/veco/radicle/follow",
                post(veco_radicle_follow_peer),
            )
            .route(
                "/bff/v1/veco/radicle/follow/{nid}",
                delete(veco_radicle_unfollow_peer),
            )
            .route("/bff/v1/veco/radicle/block", post(veco_radicle_block_peer))
            .route(
                "/bff/v1/veco/radicle/inventory",
                post(veco_radicle_announce_inventory),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/settings",
                get(veco_settings).post(veco_update_settings),
            )
            .route("/bff/v1/veco/repo/{repo}/webhooks", post(veco_add_webhook))
            .route(
                "/bff/v1/veco/repo/{repo}/webhooks/deliveries",
                get(veco_webhook_deliveries),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/webhooks/replay",
                post(veco_replay_webhook_body),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/webhooks/{hook_id}",
                delete(veco_delete_webhook),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/webhooks/{hook_id}/test",
                post(veco_test_webhook),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/webhooks/{hook_id}/replay",
                post(veco_replay_webhook),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/deploy-keys",
                post(veco_add_deploy_key),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/deploy-keys/{key_id}",
                delete(veco_delete_deploy_key),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/collaborators",
                post(veco_add_collaborator),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/collaborators/{username}",
                delete(veco_remove_collaborator),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/branch-protections",
                post(veco_add_branch_protection),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/branch-protections/{id}",
                delete(veco_delete_branch_protection),
            )
            .route("/bff/v1/veco/repo/{repo}/labels", post(veco_create_label))
            .route(
                "/bff/v1/veco/repo/{repo}/labels/{name}",
                delete(veco_delete_label),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/milestones",
                post(veco_create_milestone),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/milestones/{title}",
                delete(veco_delete_milestone),
            )
            .route("/bff/v1/veco/user/profile", post(veco_update_user_profile))
            .route("/bff/v1/veco/user/gpg-keys", post(veco_add_gpg_key))
            .route(
                "/bff/v1/veco/user/gpg-keys/{id}",
                delete(veco_delete_gpg_key),
            )
            .route(
                "/bff/v1/veco/mirrors/namespace",
                post(veco_set_mirror_namespace),
            )
            .route(
                "/bff/v1/veco/mirrors/hostkey",
                post(veco_trust_mirror_hostkey),
            )
            .route("/bff/v1/veco/search", get(veco_search))
            .route("/bff/v1/veco/search/issues", get(veco_search_issues))
            .route("/bff/v1/veco/search/patches", get(veco_search_patches))
            .route("/bff/v1/veco/trash/{id}/restore", post(veco_restore_trash))
            .route("/bff/v1/veco/trash/{id}/purge", delete(veco_purge_trash))
            .route("/bff/v1/veco/acl/audit", get(veco_acl_audit))
            .route(
                "/bff/v1/veco/acl/policy",
                get(veco_get_acl_policy).put(veco_put_acl_policy),
            )
            .route("/bff/v1/veco/acl/check", post(veco_check_acl))
            .route("/bff/v1/veco/doctor", get(veco_doctor))
            .route("/bff/v1/veco/tokens", post(veco_create_pat))
            .route("/bff/v1/veco/tokens/{id}", delete(veco_revoke_pat))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        Box::pin(async move {
            let status = self.backend.check_readiness().await;
            ("veco".to_owned(), status)
        })
    }

    fn list_ssh_keys(&self, id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(
            async move { self.backend.list_ssh_keys(&id).await },
        ))
    }

    fn add_ssh_key(
        &self,
        id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            if !halo_core::format::validate_ssh_pubkey(&req.public_key) {
                return Err(BffError::bad_request("invalid OpenSSH public key"));
            }
            self.backend.add_ssh_key(&id, &req).await
        }))
    }

    fn delete_ssh_key(
        &self,
        id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        Some(Box::pin(async move {
            self.backend.delete_ssh_key(&id, &key_id).await?;
            Ok(ActionResult {
                ok: true,
                message: "SSH key removed".to_owned(),
                redirect: None,
            })
        }))
    }
}

// ---------------------------------------------------------------------------
// Axum Route Handlers
// ---------------------------------------------------------------------------

pub struct ChannelStream {
    rx: mpsc::Receiver<Result<SseEvent, Infallible>>,
}

impl Stream for ChannelStream {
    type Item = Result<SseEvent, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

#[derive(Deserialize, Default)]
struct EventsSseQuery {
    #[serde(default, rename = "type")]
    event_type: Option<String>,
    #[serde(default)]
    repo: Option<String>,
}

async fn veco_events_sse(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<EventsSseQuery>,
) -> BffResult<Sse<impl Stream<Item = Result<SseEvent, Infallible>> + use<>>> {
    let id = state.host.identity(&headers);
    state
        .backend
        .events_sse(&id, q.event_type.as_deref(), q.repo.as_deref())
        .await
}

async fn veco_create_user(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateUserReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.create_user(&id, &req).await?))
}

async fn veco_delete_user(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(username): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    let username = decode_percent(&username);
    Ok(Json(state.backend.delete_user(&id, &username).await?))
}

async fn veco_overview(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<VecoOverview>> {
    let id = state.host.identity(&headers);
    Ok(Json(state.backend.overview(&id).await?))
}

async fn veco_create_repo(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_repo(&id, &req).await?))
}

#[derive(Deserialize)]
struct PathQuery {
    path: String,
}

async fn veco_create_folder(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateFolderReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_folder(&id, &req).await?))
}

async fn veco_rename_folder(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RenameFolderReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.rename_folder(&id, &req).await?))
}

async fn veco_delete_folder(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<PathQuery>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_folder(&id, &q.path).await?))
}

async fn veco_create_org(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateOrgReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_org(&id, &req).await?))
}

async fn veco_update_org(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(org): Path<String>,
    Json(req): Json<UpdateOrgReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.update_org(&id, &org, &req).await?))
}

async fn veco_delete_org(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(org): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_org(&id, &org).await?))
}

async fn veco_add_org_member(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(org): Path<String>,
    Json(req): Json<OrgMemberReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.add_org_member(&id, &org, &req).await?))
}

async fn veco_remove_org_member(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((org, user)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.remove_org_member(&id, &org, &user).await?,
    ))
}

async fn veco_create_team(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(org): Path<String>,
    Json(req): Json<CreateTeamReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_team(&id, &org, &req).await?))
}

async fn veco_delete_team(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((org, team)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let team = decode_percent(&team);
    Ok(Json(state.backend.delete_team(&id, &org, &team).await?))
}

async fn veco_add_team_member(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((org, team)): Path<(String, String)>,
    Json(req): Json<TeamMemberReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let team = decode_percent(&team);
    Ok(Json(
        state
            .backend
            .add_team_member(&id, &org, &team, &req)
            .await?,
    ))
}

async fn veco_remove_team_member(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((org, team, user)): Path<(String, String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let team = decode_percent(&team);
    let user = decode_percent(&user);
    Ok(Json(
        state
            .backend
            .remove_team_member(&id, &org, &team, &user)
            .await?,
    ))
}

async fn veco_repo_summary(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<GitRepoSummary>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.repo_summary(&id, &repo).await?))
}

async fn veco_toggle_star(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<ToggleBoolReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.toggle_star(&id, &repo, req.value).await?,
    ))
}

async fn veco_toggle_watch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<ToggleBoolReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.toggle_watch(&id, &repo, req.value).await?,
    ))
}

async fn veco_fork_repo(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    req: Option<Json<ForkRepoReq>>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let opts = req.map(|Json(v)| v).unwrap_or_default();
    Ok(Json(state.backend.fork_repo(&id, &repo, &opts).await?))
}

async fn veco_sync_fork(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.sync_fork(&id, &repo).await?))
}

async fn veco_move_repo(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<MoveRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.move_repo(&id, &repo, &req).await?))
}

async fn veco_trash_repo(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.trash_repo(&id, &repo).await?))
}

#[derive(Deserialize)]
struct RefPathQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    #[serde(default)]
    path: String,
}

async fn veco_tree(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<RepoTreeView>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .tree(&id, &repo, q.git_ref.as_deref(), &q.path)
            .await?,
    ))
}

#[derive(Deserialize)]
struct RawFileQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    path: String,
    #[serde(default)]
    download: Option<bool>,
}

#[derive(Deserialize)]
struct BookChapterQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    slug: String,
}

#[derive(Deserialize)]
struct CompareQuery {
    base: String,
    head: String,
}

async fn veco_files_list(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<Vec<String>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .files_list(&id, &repo, q.git_ref.as_deref())
            .await?,
    ))
}

async fn veco_blob(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<RepoBlobView>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .blob(&id, &repo, q.git_ref.as_deref(), &q.path)
            .await?,
    ))
}

async fn veco_raw_file(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RawFileQuery>,
) -> BffResult<Response> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let (bytes, ct) = state
        .backend
        .raw_file(&id, &repo, q.git_ref.as_deref(), &q.path)
        .await?;
    let safe_ct = sanitize_raw_content_type(&q.path, &ct);
    let mut rh = HeaderMap::new();
    rh.insert(
        axum_header::CONTENT_TYPE,
        HeaderValue::from_str(&safe_ct)
            .unwrap_or_else(|_| HeaderValue::from_static("text/plain; charset=utf-8")),
    );
    rh.insert(
        axum_header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    rh.insert(
        axum_header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    rh.insert(
        axum_header::ACCEPT_RANGES,
        HeaderValue::from_static("bytes"),
    );
    rh.insert(
        axum_header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    if q.download.unwrap_or(false) || safe_ct == "application/pdf" {
        let fname = q
            .path
            .rsplit('/')
            .next()
            .unwrap_or("file")
            .replace('"', "_");
        if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{fname}\"")) {
            rh.insert(axum_header::CONTENT_DISPOSITION, cd);
        }
    }
    let total = bytes.len();
    if let Some(range_hdr) = headers
        .get(axum_header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("bytes="))
        && let Some((start_s, end_s)) = range_hdr.split_once('-')
        && total > 0
    {
        let start = if start_s.is_empty() {
            let suffix = end_s.parse::<usize>().unwrap_or(0);
            total.saturating_sub(suffix)
        } else {
            start_s.parse::<usize>().unwrap_or(0)
        };
        let end = if start_s.is_empty() || end_s.is_empty() {
            total - 1
        } else {
            end_s.parse::<usize>().unwrap_or(total - 1).min(total - 1)
        };
        if start <= end && start < total {
            let slice = bytes.slice(start..=end);
            if let Ok(cr) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")) {
                rh.insert(axum_header::CONTENT_RANGE, cr);
            }
            if let Ok(cl) = HeaderValue::from_str(&slice.len().to_string()) {
                rh.insert(axum_header::CONTENT_LENGTH, cl);
            }
            return Ok((StatusCode::PARTIAL_CONTENT, rh, slice).into_response());
        }
    }
    Ok((StatusCode::OK, rh, bytes).into_response())
}

async fn veco_rss(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Response> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let xml = state
        .backend
        .rss_feed(&id, &repo, q.git_ref.as_deref())
        .await?;
    let mut rh = HeaderMap::new();
    rh.insert(
        axum_header::CONTENT_TYPE,
        HeaderValue::from_static("application/rss+xml; charset=utf-8"),
    );
    Ok((StatusCode::OK, rh, xml).into_response())
}

async fn veco_badge_svg(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, kind)): Path<(String, String)>,
) -> BffResult<Response> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let kind = decode_percent(&kind);
    let svg = state.backend.badge_svg(&id, &repo, &kind).await?;
    let mut rh = HeaderMap::new();
    rh.insert(
        axum_header::CONTENT_TYPE,
        HeaderValue::from_static("image/svg+xml; charset=utf-8"),
    );
    rh.insert(
        axum_header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    rh.insert(
        axum_header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    rh.insert(
        axum_header::CACHE_CONTROL,
        HeaderValue::from_static(if id.signed_in() {
            "private, no-store"
        } else {
            "public, max-age=60"
        }),
    );
    Ok((StatusCode::OK, rh, svg).into_response())
}

async fn veco_book(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<Option<RepoBook>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.book(&id, &repo, q.git_ref.as_deref()).await?,
    ))
}

#[derive(Deserialize)]
struct BookSearchQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    q: String,
}

#[derive(Deserialize)]
struct GraphQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    revset: Option<String>,
}

#[derive(Deserialize)]
struct PulseQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    #[serde(default)]
    days: Option<u32>,
}

#[derive(Deserialize)]
struct HeatmapQuery {
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    days: Option<u32>,
}

async fn veco_book_chapter(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<BookChapterQuery>,
) -> BffResult<Json<RepoBookChapter>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .book_chapter(&id, &repo, q.git_ref.as_deref(), &q.slug)
            .await?,
    ))
}

async fn veco_book_search(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<BookSearchQuery>,
) -> BffResult<Json<Vec<BookSearchHit>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .book_search(&id, &repo, q.git_ref.as_deref(), &q.q)
            .await?,
    ))
}

async fn veco_markdown_preview(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<MarkdownPreviewReq>,
) -> BffResult<Json<MarkdownPreviewResp>> {
    let id = state.host.identity(&headers);
    Ok(Json(state.backend.markdown_preview(&id, &req).await?))
}

async fn veco_graph(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<GraphQuery>,
) -> BffResult<Json<Vec<GraphCommitItem>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .graph(
                &id,
                &repo,
                q.git_ref.as_deref(),
                q.limit,
                q.revset.as_deref(),
            )
            .await?,
    ))
}

async fn veco_symbols(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<Vec<SymbolItem>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .symbols(&id, &repo, q.git_ref.as_deref(), &q.path)
            .await?,
    ))
}

async fn veco_treemap(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<TreemapResponse>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .treemap(&id, &repo, q.git_ref.as_deref())
            .await?,
    ))
}

async fn veco_pulse(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<PulseQuery>,
) -> BffResult<Json<RepoPulse>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .pulse(&id, &repo, q.git_ref.as_deref(), q.days)
            .await?,
    ))
}

async fn veco_ecosystem(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<RepoEcosystemView>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .ecosystem(&id, &repo, q.git_ref.as_deref())
            .await?,
    ))
}

async fn veco_activity_heatmap(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<HeatmapQuery>,
) -> BffResult<Json<Vec<DailyCount>>> {
    let id = state.host.identity(&headers);
    Ok(Json(
        state
            .backend
            .activity_heatmap(&id, q.owner.as_deref(), q.days)
            .await?,
    ))
}

async fn veco_compare(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<CompareQuery>,
) -> BffResult<Json<CompareResult>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.compare(&id, &repo, &q.base, &q.head).await?,
    ))
}

async fn veco_diff(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<CompareQuery>,
) -> BffResult<Json<CompareResult>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.diff(&id, &repo, &q.base, &q.head).await?,
    ))
}

#[derive(Deserialize)]
struct GenericInterdiffQuery {
    from_base: String,
    from_head: String,
    to_base: String,
    to_head: String,
}

async fn veco_interdiff(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<GenericInterdiffQuery>,
) -> BffResult<Json<InterdiffResult>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .interdiff(
                &id,
                &repo,
                &q.from_base,
                &q.from_head,
                &q.to_base,
                &q.to_head,
            )
            .await?,
    ))
}

#[derive(Deserialize, Default)]
struct EvologQuery {
    #[serde(default)]
    change_id: Option<String>,
    #[serde(default)]
    rev: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn veco_jj_evolog(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<EvologQuery>,
) -> BffResult<Json<EvologReport>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .jj_evolog(
                &id,
                &repo,
                q.change_id.as_deref(),
                q.rev.as_deref(),
                q.limit,
            )
            .await?,
    ))
}

#[derive(Deserialize, Default)]
struct JjConflictsQuery {
    #[serde(default)]
    rev: Option<String>,
}

async fn veco_jj_conflicts(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<JjConflictsQuery>,
) -> BffResult<Json<Vec<JjFileConflict>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .jj_conflicts(&id, &repo, q.rev.as_deref())
            .await?,
    ))
}

#[derive(Deserialize, Default)]
struct JjOpsQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn veco_jj_ops(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<JjOpsQuery>,
) -> BffResult<Json<Vec<JjOpEntry>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.jj_ops(&id, &repo, q.limit).await?))
}

async fn veco_jj_undo(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<JjUndoReq>,
) -> BffResult<Json<JjUndoReport>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.jj_undo(&id, &repo, &req).await?))
}

async fn veco_trigger_ci(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<TriggerCiReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.trigger_ci(&id, &repo, &req).await?))
}

#[derive(Deserialize, Default)]
struct CiRunsQuery {
    #[serde(default)]
    branch: Option<String>,
    #[serde(default, alias = "state")]
    status: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

async fn veco_ci_runs(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<CiRunsQuery>,
) -> BffResult<Json<Vec<CastRunSummary>>> {
    let id = state.host.identity(&headers);
    Ok(Json(
        state
            .backend
            .ci_runs(
                &id,
                &repo,
                q.branch.as_deref(),
                q.status.as_deref(),
                q.limit,
            )
            .await?,
    ))
}

async fn veco_cancel_ci_run(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CancelCiRunReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.cancel_ci_run(&id, &repo, &req.id).await?,
    ))
}

async fn veco_tags(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<TagInfo>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.tags(&id, &repo).await?))
}

async fn veco_create_tag(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateTagReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.create_tag(&id, &repo, &req).await?))
}

async fn veco_delete_tag(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, tag)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let tag = decode_percent(&tag);
    Ok(Json(state.backend.delete_tag(&id, &repo, &tag).await?))
}

async fn veco_branches(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<BranchInfo>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.branches_info(&id, &repo).await?))
}

async fn veco_save_file(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SaveFileReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.save_file(&id, &repo, &req).await?))
}

async fn veco_delete_file(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<DeleteFileReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.delete_file(&id, &repo, &req).await?))
}

#[derive(Deserialize)]
struct ArchiveQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    #[serde(default)]
    format: Option<String>,
}

async fn veco_archive(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<ArchiveQuery>,
) -> BffResult<Response> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let git_ref = q.git_ref.as_deref().unwrap_or("HEAD");
    let fmt = match q.format.as_deref() {
        Some("zip") => "zip",
        _ => "tar.gz",
    };
    let bytes = state.backend.archive(&id, &repo, git_ref, fmt).await?;
    let name: String = repo
        .rsplit('/')
        .next()
        .unwrap_or("repo")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe_ref: String = git_ref
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ct = if fmt == "zip" {
        "application/zip"
    } else {
        "application/gzip"
    };
    let mut rh = HeaderMap::new();
    rh.insert(axum_header::CONTENT_TYPE, HeaderValue::from_static(ct));
    rh.insert(
        axum_header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    if let Ok(cd) =
        HeaderValue::from_str(&format!("attachment; filename=\"{name}-{safe_ref}.{fmt}\""))
    {
        rh.insert(axum_header::CONTENT_DISPOSITION, cd);
    }
    Ok((StatusCode::OK, rh, bytes).into_response())
}

async fn veco_create_branch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateBranchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.create_branch(&id, &repo, &req).await?))
}

async fn veco_delete_branch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, branch)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let branch = decode_percent(&branch);
    Ok(Json(
        state.backend.delete_branch(&id, &repo, &branch).await?,
    ))
}

#[derive(Deserialize)]
struct CommitsQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    skip: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn veco_commits(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<CommitsQuery>,
) -> BffResult<Json<Vec<GitCommitItem>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .commits_filtered(
                &id,
                &repo,
                q.git_ref.as_deref(),
                q.path.as_deref(),
                q.skip,
                q.limit,
            )
            .await?,
    ))
}

async fn veco_commit_detail(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, sha)): Path<(String, String)>,
) -> BffResult<Json<GitCommitItem>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.commit_detail(&id, &repo, &sha).await?))
}

async fn veco_commit_cherry_pick(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CommitOpReq>,
) -> BffResult<Json<CommitOpResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.commit_cherry_pick(&id, &repo, &req).await?,
    ))
}

async fn veco_commit_revert(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CommitOpReq>,
) -> BffResult<Json<CommitOpResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.commit_revert(&id, &repo, &req).await?))
}

async fn veco_upload_attachment(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<UploadAttachmentReq>,
) -> BffResult<Json<AttachmentMeta>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.upload_attachment(&id, &repo, &req).await?,
    ))
}

async fn veco_get_attachment(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, att_id, filename)): Path<(String, String, String)>,
) -> BffResult<Response> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let resp = state
        .backend
        .get_attachment(&id, &repo, &att_id, &filename)
        .await?;
    let safe_ct = sanitize_attachment_content_type(resp.content_type.as_deref(), &filename);
    let mut rh = HeaderMap::new();
    let ct = HeaderValue::from_str(&safe_ct)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    rh.insert(axum_header::CONTENT_TYPE, ct);
    let disp_header = format_attachment_disposition(&filename, is_safe_inline_image_mime(&safe_ct));
    if let Ok(cd) = HeaderValue::from_str(&disp_header) {
        rh.insert(axum_header::CONTENT_DISPOSITION, cd);
    }
    rh.insert(
        axum_header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    rh.insert(
        axum_header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    rh.insert(
        axum_header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    Ok((StatusCode::OK, rh, resp.bytes).into_response())
}

async fn veco_blame(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<Vec<BlameLine>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .blame(&id, &repo, q.git_ref.as_deref(), &q.path)
            .await?,
    ))
}

async fn veco_issues(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<GitIssue>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.issues(&id, &repo).await?))
}

async fn veco_create_issue(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateIssueReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.create_issue(&id, &repo, &req).await?))
}

async fn veco_comment_issue(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CommentIssueReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.comment_issue(&id, &repo, &req).await?))
}

async fn veco_set_issue_state(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetStateReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.set_issue_state(&id, &repo, &req).await?))
}

async fn veco_update_issue_meta(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<UpdateIssueMetaReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.update_issue_meta(&id, &repo, &req).await?,
    ))
}

async fn veco_edit_issue(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<EditIssueReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.edit_issue(&id, &repo, &req).await?))
}

async fn veco_set_issue_milestone(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetMilestoneReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.set_issue_milestone(&id, &repo, &req).await?,
    ))
}

async fn veco_set_issue_pin(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetPinReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.set_issue_pin(&id, &repo, &req).await?))
}

async fn veco_set_issue_lock(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetLockReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.set_issue_lock(&id, &repo, &req).await?))
}

async fn veco_edit_issue_comment(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<EditCommentReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.edit_issue_comment(&id, &repo, &req).await?,
    ))
}

async fn veco_delete_issue(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<ItemIdReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_issue(&id, &repo, &req.id).await?))
}

async fn veco_transfer_issue(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<TransferIssueReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.transfer_issue(&id, &repo, &req).await?))
}

async fn veco_react_issue(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, issue_id)): Path<(String, String)>,
    Json(req): Json<ReactReq>,
) -> BffResult<Json<GitIssue>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let issue_id = decode_percent(&issue_id);
    Ok(Json(
        state
            .backend
            .react_issue(&id, &repo, &issue_id, &req)
            .await?,
    ))
}

async fn veco_repo_forks(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<GitRepoSummary>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.repo_forks(&id, &repo).await?))
}

#[derive(Deserialize, Default)]
struct TemplatesQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
}

async fn veco_repo_templates(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<TemplatesQuery>,
) -> BffResult<Json<RepoTemplates>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .repo_templates(&id, &repo, q.git_ref.as_deref())
            .await?,
    ))
}

async fn veco_lfs_locks(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<LfsLockInfo>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.lfs_locks(&id, &repo).await?))
}

#[derive(Deserialize)]
struct LfsDownloadQuery {
    oid: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    name: Option<String>,
}

async fn veco_lfs_download(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<LfsDownloadQuery>,
) -> BffResult<Response> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let filename = q
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit('/').next().unwrap_or(s))
        .unwrap_or(&q.oid);
    match state
        .backend
        .lfs_download(&id, &repo, &q.oid, q.size)
        .await?
    {
        UpstreamAssetResponse::Redirect(loc) => {
            let mut rh = HeaderMap::new();
            if let Ok(lv) = HeaderValue::from_str(&loc) {
                rh.insert(axum_header::LOCATION, lv);
            }
            rh.insert(
                axum_header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            Ok((StatusCode::TEMPORARY_REDIRECT, rh).into_response())
        }
        UpstreamAssetResponse::Bytes {
            bytes,
            content_type,
        } => {
            let mut rh = HeaderMap::new();
            let ct = content_type
                .as_deref()
                .and_then(|s| HeaderValue::from_str(s).ok())
                .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
            rh.insert(axum_header::CONTENT_TYPE, ct);
            rh.insert(
                axum_header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            rh.insert(
                axum_header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            let safe_name: String = filename
                .chars()
                .map(|c| {
                    if c == '"' || c == '\\' || c.is_control() {
                        '_'
                    } else {
                        c
                    }
                })
                .collect();
            if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\""))
            {
                rh.insert(axum_header::CONTENT_DISPOSITION, cd);
            }
            Ok((StatusCode::OK, rh, bytes).into_response())
        }
    }
}

async fn veco_react_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, patch_id)): Path<(String, String)>,
    Json(req): Json<ReactReq>,
) -> BffResult<Json<GitPatch>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let patch_id = decode_percent(&patch_id);
    Ok(Json(
        state
            .backend
            .react_patch(&id, &repo, &patch_id, &req)
            .await?,
    ))
}

async fn veco_patch_readiness(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, patch_id)): Path<(String, String)>,
) -> BffResult<Json<PatchReadiness>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let patch_id = decode_percent(&patch_id);
    Ok(Json(
        state.backend.patch_readiness(&id, &repo, &patch_id).await?,
    ))
}

async fn veco_patch_suggested_reviewers(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, patch_id)): Path<(String, String)>,
) -> BffResult<Json<Vec<ReviewerSuggestion>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let patch_id = decode_percent(&patch_id);
    Ok(Json(
        state
            .backend
            .patch_suggested_reviewers(&id, &repo, &patch_id)
            .await?,
    ))
}

async fn veco_patches(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<GitPatch>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.patches(&id, &repo).await?))
}

async fn veco_create_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreatePatchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.create_patch(&id, &repo, &req).await?))
}

async fn veco_review_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<ReviewPatchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.review_patch(&id, &repo, &req).await?))
}

async fn veco_merge_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<MergePatchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.merge_patch(&id, &repo, &req).await?))
}

#[derive(Deserialize)]
struct IdQuery {
    id: String,
}

async fn veco_patch_mergeable(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<IdQuery>,
) -> BffResult<Json<PatchMergeability>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.patch_mergeable(&id, &repo, &q.id).await?,
    ))
}

async fn veco_patch_diff(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<IdQuery>,
) -> BffResult<Json<CompareResult>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.patch_diff(&id, &repo, &q.id).await?))
}

#[derive(Deserialize, Default)]
struct PatchInterdiffQuery {
    #[serde(default)]
    from_rev: Option<String>,
    #[serde(default)]
    to_rev: Option<String>,
}

async fn veco_patch_interdiff(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, patch_id)): Path<(String, String)>,
    Query(q): Query<PatchInterdiffQuery>,
) -> BffResult<Json<InterdiffResult>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    let patch_id = decode_percent(&patch_id);
    Ok(Json(
        state
            .backend
            .patch_interdiff(
                &id,
                &repo,
                &patch_id,
                q.from_rev.as_deref(),
                q.to_rev.as_deref(),
            )
            .await?,
    ))
}

async fn veco_revert_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, patch_id)): Path<(String, String)>,
    Json(req): Json<RevertPatchReq>,
) -> BffResult<Json<GitPatch>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let patch_id = decode_percent(&patch_id);
    Ok(Json(
        state
            .backend
            .revert_patch(&id, &repo, &patch_id, &req)
            .await?,
    ))
}

async fn veco_patch_stack_sync(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<StackSyncReq>,
) -> BffResult<Json<serde_json::Value>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.patch_stack_sync(&id, &repo, &req).await?,
    ))
}

async fn veco_patch_stack_restack(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<StackRestackReq>,
) -> BffResult<Json<StackRestackReport>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.patch_stack_restack(&id, &repo, &req).await?,
    ))
}

async fn veco_patch_stack_merge(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<StackMergeReq>,
) -> BffResult<Json<StackMergeReport>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.patch_stack_merge(&id, &repo, &req).await?,
    ))
}

async fn veco_update_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<UpdatePatchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.update_patch(&id, &repo, &req).await?))
}

async fn veco_edit_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<EditPatchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.edit_patch(&id, &repo, &req).await?))
}

async fn veco_label_patch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<LabelItemReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.label_patch(&id, &repo, &req).await?))
}

async fn veco_set_patch_milestone(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetMilestoneReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.set_patch_milestone(&id, &repo, &req).await?,
    ))
}

async fn veco_set_patch_lock(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetLockReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.set_patch_lock(&id, &repo, &req).await?))
}

async fn veco_edit_patch_comment(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<EditCommentReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.edit_patch_comment(&id, &repo, &req).await?,
    ))
}

async fn veco_update_patch_branch(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<UpdatePatchBranchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.update_patch_branch(&id, &repo, &req).await?,
    ))
}

async fn veco_set_patch_state(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetStateReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.set_patch_state(&id, &repo, &req).await?))
}

#[derive(Deserialize)]
struct DeleteReleaseLinkQuery {
    tag: String,
    name: String,
}

async fn veco_release_links(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<ReleaseLink>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.release_links(&id, &repo).await?))
}

async fn veco_create_release_link(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateReleaseLinkReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.create_release_link(&id, &repo, &req).await?,
    ))
}

async fn veco_delete_release_link(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<DeleteReleaseLinkQuery>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .delete_release_link(&id, &repo, &q.tag, &q.name)
            .await?,
    ))
}

async fn veco_releases(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<GitRelease>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.releases(&id, &repo).await?))
}

async fn veco_create_release(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateReleaseReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.create_release(&id, &repo, &req).await?))
}

async fn veco_edit_release(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<EditReleaseReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.edit_release(&id, &repo, &req).await?))
}

async fn veco_delete_release(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, tag)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_release(&id, &repo, &tag).await?))
}

async fn veco_upload_release_asset(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, tag)): Path<(String, String)>,
    mut multipart: Multipart,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let mut name = String::new();
    let mut bytes: Option<Bytes> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| BffError::bad_request(format!("multipart error: {e}")))?
    {
        if field.name() == Some("file") {
            name = field.file_name().unwrap_or("asset.bin").to_owned();
            bytes = Some(
                field
                    .bytes()
                    .await
                    .map_err(|e| BffError::bad_request(format!("asset read failed: {e}")))?,
            );
        }
    }
    let payload = bytes.ok_or_else(|| BffError::bad_request("missing file field"))?;
    Ok(Json(
        state
            .backend
            .upload_release_asset(&id, &repo, &tag, &name, payload)
            .await?,
    ))
}

async fn veco_download_release_asset(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, tag, name)): Path<(String, String, String)>,
) -> BffResult<Response> {
    let id = state.host.identity(&headers);
    match state
        .backend
        .download_release_asset(&id, &repo, &tag, &name)
        .await?
    {
        UpstreamAssetResponse::Redirect(loc) => {
            let mut rh = HeaderMap::new();
            if let Ok(lv) = HeaderValue::from_str(&loc) {
                rh.insert(axum_header::LOCATION, lv);
            }
            Ok((StatusCode::TEMPORARY_REDIRECT, rh).into_response())
        }
        UpstreamAssetResponse::Bytes {
            bytes,
            content_type,
        } => {
            let mut rh = HeaderMap::new();
            let ct = content_type
                .as_deref()
                .and_then(|s| HeaderValue::from_str(s).ok())
                .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
            rh.insert(axum_header::CONTENT_TYPE, ct);
            let safe_name = name.replace('"', "_");
            if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\""))
            {
                rh.insert(axum_header::CONTENT_DISPOSITION, cd);
            }
            Ok((StatusCode::OK, rh, bytes).into_response())
        }
    }
}

#[derive(Deserialize)]
struct WikiHistoryQuery {
    slug: String,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    commit: Option<String>,
}

async fn veco_wiki(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<WikiPage>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.wiki(&id, &repo).await?))
}

async fn veco_wiki_history(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<WikiHistoryQuery>,
) -> BffResult<Json<WikiHistoryResponse>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .wiki_history(&id, &repo, &q.slug, q.limit, q.commit.as_deref())
            .await?,
    ))
}

async fn veco_save_wiki(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SaveWikiReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.save_wiki(&id, &repo, &req).await?))
}

async fn veco_delete_wiki(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, slug)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let slug = decode_percent(&slug);
    Ok(Json(state.backend.delete_wiki(&id, &repo, &slug).await?))
}

async fn veco_mirrors(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<MirrorLink>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.mirrors(&id, &repo).await?))
}

async fn veco_save_mirror(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SaveMirrorReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.save_mirror(&id, &repo, &req).await?))
}

async fn veco_delete_mirror(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, mirror_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.delete_mirror(&id, &repo, &mirror_id).await?,
    ))
}

async fn veco_probe_mirror(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<ProbeMirrorReq>,
) -> BffResult<Json<MirrorProbeResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.probe_mirror(&id, &repo, &req).await?))
}

async fn veco_sync_mirror(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.sync_mirror(&id, &repo).await?))
}

async fn veco_radicle(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<RadicleRepoState>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.radicle(&id, &repo).await?))
}

async fn veco_set_radicle(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SetRadicleReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .set_radicle_publish(&id, &repo, req.value, req.scope.as_deref())
            .await?,
    ))
}

async fn veco_radicle_sync(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.radicle_sync(&id, &repo).await?))
}

async fn veco_radicle_delegates(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<RadicleDelegateReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.radicle_delegate(&id, &repo, &req).await?,
    ))
}

async fn veco_radicle_threshold(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<RadicleThresholdReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .radicle_set_threshold(&id, &repo, req.threshold)
            .await?,
    ))
}

async fn veco_radicle_proposals(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<RadicleProposalActionReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.radicle_act_proposal(&id, &repo, &req).await?,
    ))
}

async fn veco_radicle_node(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<RadicleNodeDetails>> {
    let id = state.host.identity(&headers);
    Ok(Json(state.backend.radicle_node_details(&id).await?))
}

#[derive(Deserialize, Default)]
struct RadicleRoutingQuery {
    #[serde(default)]
    rid: Option<String>,
    #[serde(default)]
    nid: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn veco_radicle_routing(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<RadicleRoutingQuery>,
) -> BffResult<Json<Vec<RadicleRoutingEntryView>>> {
    let id = state.host.identity(&headers);
    Ok(Json(
        state
            .backend
            .radicle_routing(&id, q.rid.as_deref(), q.nid.as_deref(), q.limit)
            .await?,
    ))
}

async fn veco_radicle_debug(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<serde_json::Value>> {
    let id = state.host.require_admin(&headers, "veco")?;
    Ok(Json(state.backend.radicle_debug(&id).await?))
}

#[derive(Deserialize, Default)]
struct RadicleExtRevQuery {
    #[serde(default)]
    rev: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

async fn veco_radicle_external_repo(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(rid): Path<String>,
    Query(q): Query<RadicleExtRevQuery>,
) -> BffResult<Json<RadicleExternalRepoDetail>> {
    let id = state.host.identity(&headers);
    let rid = decode_percent(&rid);
    Ok(Json(
        state
            .backend
            .radicle_external_repo(&id, &rid, q.rev.as_deref())
            .await?,
    ))
}

async fn veco_radicle_external_tree(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(rid): Path<String>,
    Query(q): Query<RadicleExtRevQuery>,
) -> BffResult<Json<Vec<RadicleExternalTreeEntry>>> {
    let id = state.host.identity(&headers);
    let rid = decode_percent(&rid);
    Ok(Json(
        state
            .backend
            .radicle_external_tree(&id, &rid, q.rev.as_deref(), q.path.as_deref().unwrap_or(""))
            .await?,
    ))
}

async fn veco_radicle_external_blob(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(rid): Path<String>,
    Query(q): Query<RadicleExtRevQuery>,
) -> BffResult<Json<RadicleExternalBlobView>> {
    let id = state.host.identity(&headers);
    let rid = decode_percent(&rid);
    Ok(Json(
        state
            .backend
            .radicle_external_blob(&id, &rid, q.rev.as_deref(), q.path.as_deref().unwrap_or(""))
            .await?,
    ))
}

async fn veco_radicle_import_external(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(rid): Path<String>,
    Json(req): Json<RadicleImportExternalReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    let rid = decode_percent(&rid);
    Ok(Json(
        state
            .backend
            .radicle_import_external(&id, &rid, &req)
            .await?,
    ))
}

async fn veco_radicle_seed_external(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RadicleSeedExternalReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.radicle_seed_external(&id, &req).await?))
}

async fn veco_radicle_unseed_external(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(rid): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    let rid = decode_percent(&rid);
    Ok(Json(
        state.backend.radicle_unseed_external(&id, &rid).await?,
    ))
}

async fn veco_radicle_fetch_rid(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RadicleFetchExternalReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.radicle_fetch_rid(&id, &req).await?))
}

async fn veco_radicle_connect_peer(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RadicleConnectPeerReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.radicle_connect_peer(&id, &req).await?))
}

async fn veco_radicle_disconnect_peer(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RadiclePeerNidReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(
        state.backend.radicle_disconnect_peer(&id, &req.nid).await?,
    ))
}

async fn veco_radicle_follow_peer(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RadicleFollowPeerReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.radicle_follow_peer(&id, &req).await?))
}

async fn veco_radicle_unfollow_peer(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(nid): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    let nid = decode_percent(&nid);
    Ok(Json(state.backend.radicle_unfollow_peer(&id, &nid).await?))
}

async fn veco_radicle_block_peer(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RadiclePeerNidReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.radicle_block_peer(&id, &req.nid).await?))
}

async fn veco_radicle_announce_inventory(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.radicle_announce_inventory(&id).await?))
}

async fn veco_radicle_reconcile(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    body: Option<Json<RadicleReconcileReq>>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    let reinit_missing = body.map(|b| b.0.reinit_missing).unwrap_or(false);
    Ok(Json(
        state.backend.radicle_reconcile(&id, reinit_missing).await?,
    ))
}

async fn veco_settings(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<RepoSettingsView>> {
    let id = state.host.require_signed_in(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.settings(&id, &repo).await?))
}

async fn veco_update_settings(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<UpdateRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.update_repo_settings(&id, &repo, &req).await?,
    ))
}

async fn veco_add_webhook(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<AddWebhookReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.add_webhook(&id, &repo, &req).await?))
}

async fn veco_delete_webhook(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, hook_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.delete_webhook(&id, &repo, &hook_id).await?,
    ))
}

#[derive(Deserialize)]
struct LimitQuery {
    #[serde(default)]
    limit: Option<u32>,
}

async fn veco_webhook_deliveries(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<LimitQuery>,
) -> BffResult<Json<Vec<WebhookDelivery>>> {
    let id = state.host.require_signed_in(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .webhook_deliveries(&id, &repo, q.limit.unwrap_or(50))
            .await?,
    ))
}

async fn veco_test_webhook(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, hook_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let hook_id = decode_percent(&hook_id);
    Ok(Json(
        state.backend.test_webhook(&id, &repo, &hook_id).await?,
    ))
}

async fn veco_replay_webhook_body(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<ReplayWebhookReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .replay_webhook(&id, &repo, &req.delivery_id)
            .await?,
    ))
}

async fn veco_replay_webhook(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, delivery_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let delivery_id = decode_percent(&delivery_id);
    Ok(Json(
        state
            .backend
            .replay_webhook(&id, &repo, &delivery_id)
            .await?,
    ))
}

async fn veco_add_deploy_key(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<AddDeployKeyReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.add_deploy_key(&id, &repo, &req).await?))
}

async fn veco_delete_deploy_key(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, key_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.delete_deploy_key(&id, &repo, &key_id).await?,
    ))
}

async fn veco_add_collaborator(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CollaboratorReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.add_collaborator(&id, &repo, &req).await?,
    ))
}

async fn veco_remove_collaborator(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, username)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let username = decode_percent(&username);
    Ok(Json(
        state
            .backend
            .remove_collaborator(&id, &repo, &username)
            .await?,
    ))
}

async fn veco_add_branch_protection(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<BranchProtectionReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .add_branch_protection(&id, &repo, &req)
            .await?,
    ))
}

async fn veco_delete_branch_protection(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, rule_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state
            .backend
            .delete_branch_protection(&id, &repo, &rule_id)
            .await?,
    ))
}

async fn veco_create_label(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateLabelReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_label(&id, &repo, &req).await?))
}

async fn veco_delete_label(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, name)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_label(&id, &repo, &name).await?))
}

async fn veco_create_milestone(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateMilestoneReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.create_milestone(&id, &repo, &req).await?,
    ))
}

async fn veco_delete_milestone(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, title)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.delete_milestone(&id, &repo, &title).await?,
    ))
}

async fn veco_update_user_profile(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<UpdateUserProfileReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.update_user_profile(&id, &req).await?))
}

async fn veco_add_gpg_key(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddGpgKeyReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.add_gpg_key(&id, &req).await?))
}

async fn veco_delete_gpg_key(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(key_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_gpg_key(&id, &key_id).await?))
}

async fn veco_set_mirror_namespace(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<MirrorNamespaceReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.set_mirror_namespace(&id, &req).await?))
}

async fn veco_trust_mirror_hostkey(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<TrustHostkeyReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.trust_mirror_hostkey(&id, &req).await?))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    commits: Option<bool>,
    #[serde(default)]
    regex: Option<bool>,
    #[serde(default)]
    limit: Option<u32>,
}

async fn veco_search(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> BffResult<Json<Vec<SearchHit>>> {
    let id = state.host.identity(&headers);
    let opts = SearchOptions {
        query: q.q,
        repo: q.repo,
        commits: q.commits.unwrap_or(false),
        regex: q.regex.unwrap_or(false),
        limit: q.limit,
    };
    Ok(Json(state.backend.search(&id, &opts).await?))
}

#[derive(Deserialize, Default)]
struct TrackerSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    assignee: Option<String>,
    #[serde(default)]
    reviewer: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    milestone: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

async fn veco_search_issues(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<TrackerSearchQuery>,
) -> BffResult<Json<Vec<GlobalIssueItem>>> {
    let id = state.host.identity(&headers);
    let opts = TrackerSearchOptions {
        query: q.q,
        repo: q.repo,
        state: q.state,
        author: q.author,
        assignee: q.assignee,
        reviewer: q.reviewer,
        label: q.label,
        milestone: q.milestone,
        limit: q.limit,
    };
    Ok(Json(state.backend.search_issues(&id, &opts).await?))
}

async fn veco_search_patches(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<TrackerSearchQuery>,
) -> BffResult<Json<Vec<GlobalPatchItem>>> {
    let id = state.host.identity(&headers);
    let opts = TrackerSearchOptions {
        query: q.q,
        repo: q.repo,
        state: q.state,
        author: q.author,
        assignee: q.assignee,
        reviewer: q.reviewer,
        label: q.label,
        milestone: q.milestone,
        limit: q.limit,
    };
    Ok(Json(state.backend.search_patches(&id, &opts).await?))
}

async fn veco_restore_trash(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(trash_id): Path<String>,
    req: Option<Json<RestoreTrashReq>>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let to = req.and_then(|Json(r)| r.to);
    Ok(Json(
        state
            .backend
            .restore_trash(&id, &trash_id, to.as_deref())
            .await?,
    ))
}

async fn veco_purge_trash(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(trash_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.purge_trash(&id, &trash_id).await?))
}

#[derive(Deserialize)]
struct AclAuditQueryParams {
    #[serde(default)]
    principal: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    denied_only: Option<bool>,
    #[serde(default)]
    limit: Option<u32>,
}

async fn veco_acl_audit(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<AclAuditQueryParams>,
) -> BffResult<Json<Vec<AclAuditEntry>>> {
    let id = state.host.require_signed_in(&headers)?;
    let filter = AclAuditFilter {
        principal: q.principal,
        path: q.path,
        action: q.action,
        denied_only: q.denied_only.unwrap_or(false),
        limit: q.limit,
    };
    Ok(Json(state.backend.acl_audit(&id, &filter).await?))
}

async fn veco_get_acl_policy(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<AclPolicyResponse>> {
    let id = state.host.require_signed_in(&headers)?;
    if !id.is_admin_for("veco") && !id.roles.contains("git_admin") {
        return Err(BffError::forbidden("administrator privileges required"));
    }
    Ok(Json(state.backend.get_acl_policy(&id).await?))
}

async fn veco_put_acl_policy(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<UpdateAclPolicyReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.put_acl_policy(&id, &req).await?))
}

async fn veco_check_acl(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AclCheckReq>,
) -> BffResult<Json<AclCheckDecision>> {
    let id = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.check_acl(&id, &req).await?))
}

async fn veco_doctor(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<DoctorReport>> {
    let id = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.doctor(&id).await?))
}

async fn veco_create_pat(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreatePatReq>,
) -> BffResult<Json<CreatedPat>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_pat(&id, &req).await?))
}

async fn veco_revoke_pat(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.revoke_pat(&id, &token_id).await?))
}

// ---------------------------------------------------------------------------
// Upstream Veco Client
// ---------------------------------------------------------------------------

pub enum UpstreamAssetResponse {
    Bytes {
        bytes: Bytes,
        content_type: Option<String>,
    },
    Redirect(String),
}

pub struct UpstreamAttachmentResponse {
    pub bytes: Bytes,
    pub content_type: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct VecoAdminSnapshot {
    repos: Vec<GitRepoSummary>,
    star_users: BTreeMap<String, Vec<String>>,
    watch_users: BTreeMap<String, Vec<String>>,
    orgs: Vec<GitOrgSummary>,
    users: Vec<GitUserSummary>,
    folders: Vec<GitFolder>,
    issues: Vec<GlobalIssueItem>,
    patches: Vec<GlobalPatchItem>,
    known_hosts: Vec<KnownHostEntry>,
    radicle_online: bool,
    radicle_status: RadicleGlobalStatus,
    readyz: ReadyzInfo,
}

pub struct VecoBackend {
    http: reqwest::Client,
    socket_path: Option<PathBuf>,
    http_url: Option<String>,
    token: TokenFileLoader,
    proxy_secret: TokenFileLoader,
    state_dir: Option<PathBuf>,
    admin_user: String,
    admin_group: String,
    cache: BffCache,
    seen_users: std::sync::RwLock<HashSet<String>>,
}

impl VecoBackend {
    pub fn new(
        http: reqwest::Client,
        socket_path: Option<PathBuf>,
        http_url: Option<String>,
        token: TokenFileLoader,
        proxy_secret: TokenFileLoader,
        cache: BffCache,
    ) -> Self {
        Self::new_with_admin(
            http,
            socket_path,
            http_url,
            token,
            proxy_secret,
            None,
            "bresilla".to_owned(),
            "veco_admin".to_owned(),
            cache,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_admin(
        http: reqwest::Client,
        socket_path: Option<PathBuf>,
        http_url: Option<String>,
        token: TokenFileLoader,
        proxy_secret: TokenFileLoader,
        state_dir: Option<PathBuf>,
        admin_user: String,
        admin_group: String,
        cache: BffCache,
    ) -> Self {
        Self {
            http,
            socket_path,
            http_url,
            token,
            proxy_secret,
            state_dir,
            admin_user,
            admin_group,
            cache,
            seen_users: std::sync::RwLock::new(HashSet::new()),
        }
    }

    fn service_admin_identity(&self, _caller: &Identity) -> Identity {
        let mut roles = BTreeSet::new();
        roles.insert(self.admin_group.clone());
        Identity {
            user: Some(self.admin_user.clone()),
            roles,
        }
    }

    fn is_veco_admin(&self, caller: &Identity, users: &[GitUserSummary]) -> bool {
        if !caller.signed_in() {
            return false;
        }
        if caller.is_admin_for("veco")
            || caller.roles.contains("git_admin")
            || caller.roles.contains(&self.admin_group)
        {
            return true;
        }
        caller.user.as_deref().is_some_and(|u| {
            users
                .iter()
                .any(|rec| rec.is_admin && rec.username.eq_ignore_ascii_case(u))
        })
    }

    pub async fn check_readiness(&self) -> String {
        match self
            .call_json("GET", "/api/v1/veco/health", &Identity::default(), None)
            .await
        {
            Ok(_) => "ok".to_owned(),
            Err(e) => format!("error: {}", e.0.message),
        }
    }

    async fn build_headers(
        &self,
        caller: &Identity,
        content_type: Option<&str>,
    ) -> Vec<(String, String)> {
        let mut out = vec![("accept".to_owned(), "application/json".to_owned())];
        if let Some(ct) = content_type {
            out.push(("content-type".to_owned(), ct.to_owned()));
        }
        let proxy_secret = if caller.user.is_some() {
            self.proxy_secret.get()
        } else {
            None
        };
        if let Some(secret) = &proxy_secret {
            out.push(("x-proxy-secret".to_owned(), secret.clone()));
        }
        if let Some(user) = &caller.user {
            out.push(("x-forwarded-preferred-username".to_owned(), user.clone()));
            out.push(("x-forwarded-user".to_owned(), user.clone()));
        }
        if caller.user.is_some() && !caller.roles.is_empty() {
            let mut roles: Vec<&str> = caller.roles.iter().map(String::as_str).collect();
            roles.sort();
            out.push(("x-forwarded-groups".to_owned(), roles.join(",")));
        }
        let is_service_admin = caller.signed_in()
            && (caller.is_admin_for("veco")
                || caller.roles.contains("git_admin")
                || caller.roles.contains(&self.admin_group));
        if self.http_url.is_some()
            && proxy_secret.is_none()
            && is_service_admin
            && let Some(tok) = self.token.get()
        {
            out.push(("authorization".to_owned(), format!("Bearer {tok}")));
        }
        out
    }

    async fn call_bytes(
        &self,
        method: &str,
        path_and_query: &str,
        caller: &Identity,
        body: Option<Bytes>,
        content_type: Option<&str>,
    ) -> BffResult<Bytes> {
        self.call_bytes_with_timeout(method, path_and_query, caller, body, content_type, None)
            .await
    }

    async fn call_bytes_with_timeout(
        &self,
        method: &str,
        path_and_query: &str,
        caller: &Identity,
        body: Option<Bytes>,
        content_type: Option<&str>,
        timeout: Option<Duration>,
    ) -> BffResult<Bytes> {
        let invalidate =
            !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD");
        self.call_bytes_with_opts(
            method,
            path_and_query,
            caller,
            body,
            content_type,
            timeout,
            invalidate,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn call_bytes_with_opts(
        &self,
        method: &str,
        path_and_query: &str,
        caller: &Identity,
        body: Option<Bytes>,
        content_type: Option<&str>,
        timeout: Option<Duration>,
        invalidate_cache: bool,
    ) -> BffResult<Bytes> {
        let hdrs = self.build_headers(caller, content_type).await;
        if let Some(base) = &self.http_url {
            let url = format!("{}{}", base.trim_end_matches('/'), path_and_query);
            let m = reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|e| BffError::internal(format!("bad method: {e}")))?;
            let mut req = self.http.request(m, &url);
            if let Some(dur) = timeout {
                req = req.timeout(dur);
            }
            for (k, v) in &hdrs {
                req = req.header(k.as_str(), v.as_str());
            }
            if let Some(b) = body {
                req = req.body(b);
            }
            let res = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("veco HTTP request failed: {e}")))?;
            let st = res.status();
            let bytes = res
                .bytes()
                .await
                .map_err(|e| BffError::upstream(format!("veco HTTP read failed: {e}")))?;
            if !st.is_success() {
                let text = String::from_utf8_lossy(&bytes);
                return Err(BffError::from_upstream_response(st, &text));
            }
            if invalidate_cache {
                self.cache.invalidate_all();
            }
            return Ok(bytes);
        }

        let sock = self
            .socket_path
            .as_ref()
            .ok_or_else(|| BffError::internal("VECO_SOCKET or VECO_URL must be configured"))?;
        let stream = UnixStream::connect(sock).await.map_err(|e| {
            BffError::upstream(format!("failed to connect to {}: {e}", sock.display()))
        })?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|e| BffError::upstream(format!("veco UDS handshake failed: {e}")))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method(method)
            .uri(path_and_query)
            .header(header::HOST, "veco.local");
        for (k, v) in &hdrs {
            builder = builder.header(k.as_str(), v.as_str());
        }
        let req = builder
            .body(Full::new(body.unwrap_or_default()))
            .map_err(|e| BffError::internal(format!("failed to build UDS request: {e}")))?;
        let req_timeout = timeout.unwrap_or(Duration::from_secs(30));
        let (status, bytes) = tokio::time::timeout(req_timeout, async {
            let resp = sender
                .send_request(req)
                .await
                .map_err(|e| BffError::upstream(format!("veco UDS request failed: {e}")))?;
            let status = resp.status();
            let bytes = resp
                .into_body()
                .collect()
                .await
                .map_err(|e| BffError::upstream(format!("veco UDS read failed: {e}")))?
                .to_bytes();
            Ok::<_, BffError>((status, bytes))
        })
        .await
        .map_err(|_| {
            BffError::upstream(format!("veco UDS request timed out after {req_timeout:?}"))
        })??;
        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            return Err(BffError::from_upstream_response(
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                &text,
            ));
        }
        if invalidate_cache {
            self.cache.invalidate_all();
        }
        Ok(bytes)
    }

    async fn call_bytes_or_redirect(
        &self,
        method: &str,
        path_and_query: &str,
        caller: &Identity,
    ) -> BffResult<UpstreamAssetResponse> {
        let hdrs = self.build_headers(caller, None).await;
        if let Some(base) = &self.http_url {
            let url = format!("{}{}", base.trim_end_matches('/'), path_and_query);
            let m = reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|e| BffError::internal(format!("bad method: {e}")))?;
            let mut req = self.http.request(m, &url);
            for (k, v) in &hdrs {
                if k != "accept" {
                    req = req.header(k.as_str(), v.as_str());
                }
            }
            let res = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("veco HTTP request failed: {e}")))?;
            let st = res.status();
            if st.is_redirection()
                && let Some(loc) = res
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
            {
                return Ok(UpstreamAssetResponse::Redirect(loc.to_owned()));
            }
            let ct = res
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let bytes = res
                .bytes()
                .await
                .map_err(|e| BffError::upstream(format!("veco HTTP read failed: {e}")))?;
            if !st.is_success() {
                let text = String::from_utf8_lossy(&bytes);
                return Err(BffError::from_upstream_response(st, &text));
            }
            return Ok(UpstreamAssetResponse::Bytes {
                bytes,
                content_type: ct,
            });
        }

        let sock = self
            .socket_path
            .as_ref()
            .ok_or_else(|| BffError::internal("VECO_SOCKET or VECO_URL must be configured"))?;
        let stream = UnixStream::connect(sock).await.map_err(|e| {
            BffError::upstream(format!("failed to connect to {}: {e}", sock.display()))
        })?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|e| BffError::upstream(format!("veco UDS handshake failed: {e}")))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method(method)
            .uri(path_and_query)
            .header(header::HOST, "veco.local");
        for (k, v) in &hdrs {
            if k != "accept" {
                builder = builder.header(k.as_str(), v.as_str());
            }
        }
        let req = builder
            .body(Full::new(Bytes::new()))
            .map_err(|e| BffError::internal(format!("failed to build UDS request: {e}")))?;
        let resp = sender
            .send_request(req)
            .await
            .map_err(|e| BffError::upstream(format!("veco UDS request failed: {e}")))?;
        let status = resp.status();
        if status.is_redirection()
            && let Some(loc) = resp
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
        {
            return Ok(UpstreamAssetResponse::Redirect(loc.to_owned()));
        }
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| BffError::upstream(format!("veco UDS read failed: {e}")))?
            .to_bytes();
        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            return Err(BffError::from_upstream_response(
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                &text,
            ));
        }
        Ok(UpstreamAssetResponse::Bytes {
            bytes,
            content_type: ct,
        })
    }

    async fn call_attachment_bytes(
        &self,
        path_and_query: &str,
        caller: &Identity,
    ) -> BffResult<UpstreamAttachmentResponse> {
        let hdrs = self.build_headers(caller, None).await;
        let req_timeout = Duration::from_secs(30);
        if let Some(base) = &self.http_url {
            let url = format!("{}{}", base.trim_end_matches('/'), path_and_query);
            let mut req = self.http.get(&url).timeout(req_timeout);
            for (k, v) in &hdrs {
                if k != "accept" {
                    req = req.header(k.as_str(), v.as_str());
                }
            }
            let res = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("veco HTTP request failed: {e}")))?;
            let st = res.status();
            let content_type = res
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let bytes = res
                .bytes()
                .await
                .map_err(|e| BffError::upstream(format!("veco HTTP read failed: {e}")))?;
            if !st.is_success() {
                let text = String::from_utf8_lossy(&bytes);
                return Err(BffError::from_upstream_response(st, &text));
            }
            return Ok(UpstreamAttachmentResponse {
                bytes,
                content_type,
            });
        }

        let sock = self
            .socket_path
            .as_ref()
            .ok_or_else(|| BffError::internal("VECO_SOCKET or VECO_URL must be configured"))?;
        let stream = UnixStream::connect(sock).await.map_err(|e| {
            BffError::upstream(format!("failed to connect to {}: {e}", sock.display()))
        })?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|e| BffError::upstream(format!("veco UDS handshake failed: {e}")))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method("GET")
            .uri(path_and_query)
            .header(header::HOST, "veco.local");
        for (k, v) in &hdrs {
            if k != "accept" {
                builder = builder.header(k.as_str(), v.as_str());
            }
        }
        let req = builder
            .body(Full::new(Bytes::new()))
            .map_err(|e| BffError::internal(format!("failed to build UDS request: {e}")))?;
        let (status, content_type, bytes) = tokio::time::timeout(req_timeout, async {
            let resp = sender
                .send_request(req)
                .await
                .map_err(|e| BffError::upstream(format!("veco UDS request failed: {e}")))?;
            let status = resp.status();
            let content_type = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let bytes = resp
                .into_body()
                .collect()
                .await
                .map_err(|e| BffError::upstream(format!("veco UDS read failed: {e}")))?
                .to_bytes();
            Ok::<_, BffError>((status, content_type, bytes))
        })
        .await
        .map_err(|_| {
            BffError::upstream(format!("veco UDS request timed out after {req_timeout:?}"))
        })??;
        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            return Err(BffError::from_upstream_response(
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                &text,
            ));
        }
        Ok(UpstreamAttachmentResponse {
            bytes,
            content_type,
        })
    }

    /// Streams live Server-Sent Events from `veco` over a dedicated non-buffering UDS/HTTP connection.
    pub async fn events_sse(
        &self,
        caller: &Identity,
        event_type: Option<&str>,
        repo: Option<&str>,
    ) -> BffResult<Sse<impl Stream<Item = Result<SseEvent, Infallible>> + use<>>> {
        let hdrs = self.build_headers(caller, None).await;
        let (tx, rx) = mpsc::channel::<Result<SseEvent, Infallible>>(64);
        let mut qs = Vec::new();
        if let Some(t) = event_type.map(str::trim).filter(|s| !s.is_empty()) {
            qs.push(format!("type={}", encode_segment(t)));
        }
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            qs.push(format!("repo={}", encode_segment(r)));
        }
        let upstream_path = if qs.is_empty() {
            "/api/v1/veco/events".to_owned()
        } else {
            format!("/api/v1/veco/events?{}", qs.join("&"))
        };

        if let Some(base) = &self.http_url {
            let url = format!("{}{}", base.trim_end_matches('/'), upstream_path);
            let stream_client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| BffError::internal(format!("SSE HTTP client error: {e}")))?;
            let mut req = stream_client
                .get(&url)
                .header("accept", "text/event-stream");
            for (k, v) in &hdrs {
                if k != "accept" {
                    req = req.header(k.as_str(), v.as_str());
                }
            }
            let mut resp = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("veco SSE connect failed: {e}")))?;
            let st = resp.status();
            if !st.is_success() {
                let text = resp.text().await.unwrap_or_default();
                return Err(BffError::from_upstream_response(st, &text));
            }
            tokio::spawn(async move {
                let mut parser = SseLineParser::default();
                loop {
                    tokio::select! {
                        _ = tx.closed() => return,
                        chunk = resp.chunk() => {
                            let Ok(Some(bytes)) = chunk else {
                                return;
                            };
                            for ev in parser.push_bytes(&bytes) {
                                if tx.send(Ok(ev)).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            });
            return Ok(Sse::new(ChannelStream { rx })
                .keep_alive(KeepAlive::new().interval(Duration::from_secs(15))));
        }

        let sock = self
            .socket_path
            .as_ref()
            .ok_or_else(|| BffError::internal("VECO_SOCKET or VECO_URL must be configured"))?;
        let stream = UnixStream::connect(sock).await.map_err(|e| {
            BffError::upstream(format!("failed to connect to {}: {e}", sock.display()))
        })?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|e| BffError::upstream(format!("veco SSE UDS handshake failed: {e}")))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method("GET")
            .uri(&upstream_path)
            .header(header::HOST, "veco.local")
            .header(header::ACCEPT, "text/event-stream");
        for (k, v) in &hdrs {
            if k != "accept" {
                builder = builder.header(k.as_str(), v.as_str());
            }
        }
        let req = builder
            .body(Full::new(Bytes::new()))
            .map_err(|e| BffError::internal(format!("failed to build SSE UDS request: {e}")))?;
        let resp = sender
            .send_request(req)
            .await
            .map_err(|e| BffError::upstream(format!("veco SSE UDS request failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            let bytes = resp
                .into_body()
                .collect()
                .await
                .map(|c| c.to_bytes())
                .unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes);
            return Err(BffError::from_upstream_response(
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                &text,
            ));
        }

        let mut body = resp.into_body();
        tokio::spawn(async move {
            let mut parser = SseLineParser::default();
            loop {
                tokio::select! {
                    _ = tx.closed() => return,
                    frame_opt = body.frame() => {
                        let Some(Ok(frame)) = frame_opt else {
                            return;
                        };
                        if let Ok(data) = frame.into_data() {
                            for ev in parser.push_bytes(&data) {
                                if tx.send(Ok(ev)).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        });
        Ok(Sse::new(ChannelStream { rx })
            .keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
    }

    fn parse_json_body(raw: &[u8], path: &str) -> BffResult<serde_json::Value> {
        let text = String::from_utf8_lossy(raw);
        if text.trim().is_empty() {
            return Ok(serde_json::json!({}));
        }
        serde_json::from_str(&text)
            .map_err(|e| BffError::upstream(format!("invalid veco JSON from {path}: {e}")))
    }

    async fn call_json_long(
        &self,
        method: &str,
        path: &str,
        caller: &Identity,
        body: Option<&serde_json::Value>,
    ) -> BffResult<serde_json::Value> {
        let (bytes, ct) = match body {
            Some(v) => (
                Some(Bytes::from(
                    serde_json::to_vec(v).map_err(|e| BffError::internal(e.to_string()))?,
                )),
                Some("application/json"),
            ),
            None => (None, None),
        };
        let raw = self
            .call_bytes_with_timeout(
                method,
                path,
                caller,
                bytes,
                ct,
                Some(Duration::from_secs(180)),
            )
            .await?;
        Self::parse_json_body(&raw, path)
    }

    async fn call(
        &self,
        method: &str,
        path_and_query: &str,
        caller: &Identity,
        body: Option<Bytes>,
        content_type: Option<&str>,
    ) -> BffResult<String> {
        let bytes = self
            .call_bytes(method, path_and_query, caller, body, content_type)
            .await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn call_json(
        &self,
        method: &str,
        path: &str,
        caller: &Identity,
        body: Option<&serde_json::Value>,
    ) -> BffResult<serde_json::Value> {
        let (bytes, ct) = match body {
            Some(v) => (
                Some(Bytes::from(
                    serde_json::to_vec(v).map_err(|e| BffError::internal(e.to_string()))?,
                )),
                Some("application/json"),
            ),
            None => (None, None),
        };
        let raw = self.call_bytes(method, path, caller, bytes, ct).await?;
        Self::parse_json_body(&raw, path)
    }

    async fn call_json_no_invalidate(
        &self,
        method: &str,
        path: &str,
        caller: &Identity,
        body: Option<&serde_json::Value>,
    ) -> BffResult<serde_json::Value> {
        let (bytes, ct) = match body {
            Some(v) => (
                Some(Bytes::from(
                    serde_json::to_vec(v).map_err(|e| BffError::internal(e.to_string()))?,
                )),
                Some("application/json"),
            ),
            None => (None, None),
        };
        let raw = self
            .call_bytes_with_opts(method, path, caller, bytes, ct, None, false)
            .await?;
        Self::parse_json_body(&raw, path)
    }

    async fn discover_folders(
        &self,
        caller: &Identity,
        roots: &[String],
        repos: &[GitRepoSummary],
    ) -> Vec<GitFolder> {
        let mut seen: BTreeMap<String, GitFolder> = BTreeMap::new();
        for r in repos {
            for f in derive_folder_chain(&r.owner) {
                seen.entry(f.full_path.to_ascii_lowercase()).or_insert(f);
            }
        }
        let mut frontier: Vec<(String, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
        while !frontier.is_empty() {
            let batch = std::mem::take(&mut frontier);
            let fetched: Vec<(usize, Vec<serde_json::Value>)> = stream::iter(batch)
                .map(|(ns, depth)| async move {
                    if depth > 4 {
                        return (depth, Vec::new());
                    }
                    let q = format!("/api/v1/veco/folders?path={}", encode_segment(&ns));
                    let entries = arr_from(
                        self.call_json("GET", &q, caller, None).await.ok(),
                        "entries",
                    );
                    (depth, entries)
                })
                .buffer_unordered(16)
                .collect()
                .await;

            for (depth, entries) in fetched {
                for entry in entries {
                    if s(&entry, "kind") != "folder" {
                        continue;
                    }
                    let full = s(&entry, "path").trim_matches('/').to_owned();
                    let entry_has_repo = entry
                        .get("has_repo")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let derived = derive_folder_chain(&full);
                    let mut pushed_new = false;
                    for mut f in derived {
                        let key = f.full_path.to_ascii_lowercase();
                        if f.full_path.eq_ignore_ascii_case(&full) && entry_has_repo {
                            f.has_repo = true;
                        }
                        match seen.entry(key) {
                            std::collections::btree_map::Entry::Vacant(e) => {
                                e.insert(f);
                                pushed_new = true;
                            }
                            std::collections::btree_map::Entry::Occupied(mut e) => {
                                if f.has_repo {
                                    e.get_mut().has_repo = true;
                                }
                            }
                        }
                    }
                    if pushed_new && !full.is_empty() {
                        frontier.push((full, depth + 1));
                    }
                }
            }
        }
        let repo_paths: HashSet<String> = repos
            .iter()
            .map(|r| r.full_name.trim_matches('/').to_ascii_lowercase())
            .collect();
        for f in seen.values_mut() {
            if repo_paths.contains(&f.full_path.to_ascii_lowercase()) {
                f.has_repo = true;
            }
        }
        seen.into_values().collect()
    }

    async fn load_admin_snapshot(
        &self,
        caller: &Identity,
        admin_id: &Identity,
    ) -> VecoAdminSnapshot {
        const KEY: &str = "veco:overview:base";
        if let Some(cached) = self.cache.get_json::<VecoAdminSnapshot>(KEY).await {
            return cached;
        }

        let (health_res, rad_res, repos_res, orgs_res, users_res) = tokio::join!(
            self.call_json("GET", "/api/v1/veco/health", caller, None),
            async {
                match tokio::time::timeout(
                    Duration::from_secs(3),
                    self.call_json("GET", "/api/v1/veco/rad/status", admin_id, None),
                )
                .await
                {
                    Ok(res) => res,
                    Err(_) => Err(BffError::upstream("radicle status timed out")),
                }
            },
            self.call_json("GET", "/api/v1/veco/repos", admin_id, None),
            self.call_json("GET", "/api/v1/veco/orgs", admin_id, None),
            self.call_json("GET", "/api/v1/veco/users", admin_id, None),
        );

        let health = health_res.unwrap_or_default();
        let rad_val = rad_res.unwrap_or_default();
        let radicle_status = parse_radicle_global_status(&rad_val);
        let radicle_online = radicle_status.node_online
            || health
                .get("radicle_online")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        let readyz = ReadyzInfo {
            status: if health.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                "ready".to_owned()
            } else {
                "degraded".to_owned()
            },
            service: "veco".to_owned(),
            version: String::new(),
            checks: health,
        };

        let orgs: Vec<GitOrgSummary> = arr_from(orgs_res.ok(), "orgs")
            .into_iter()
            .map(parse_org)
            .collect();
        let users: Vec<GitUserSummary> = arr_from(users_res.ok(), "users")
            .into_iter()
            .map(parse_user)
            .collect();
        let mut star_users: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut watch_users: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut repos: Vec<GitRepoSummary> = arr_from(repos_res.ok(), "repos")
            .into_iter()
            .map(|r| {
                let rec = r.get("repo").unwrap_or(&r);
                let s_list = rec
                    .get("stars")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let w_list = rec
                    .get("watchers")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let parsed = parse_repo_summary(r, None);
                if !s_list.is_empty() {
                    star_users.insert(parsed.full_name.clone(), s_list);
                }
                if !w_list.is_empty() {
                    watch_users.insert(parsed.full_name.clone(), w_list);
                }
                parsed
            })
            .collect();

        let mut root_set: BTreeSet<String> = BTreeSet::new();
        for u in &users {
            if !u.username.is_empty() {
                root_set.insert(u.username.clone());
            }
        }
        for o in &orgs {
            if !o.name.is_empty() {
                root_set.insert(o.name.clone());
            }
        }
        for r in &repos {
            let root = root_owner_of(&r.owner);
            if !root.is_empty() {
                root_set.insert(root.to_owned());
            }
        }
        let root_names: Vec<String> = root_set.into_iter().collect();
        let repo_names: Vec<String> = repos.iter().take(24).map(|r| r.full_name.clone()).collect();

        let (folders, per_repo) = tokio::join!(
            self.discover_folders(admin_id, &root_names, &repos),
            stream::iter(repo_names)
                .map(|rn| async move {
                    let (i, p) =
                        tokio::join!(self.issues(admin_id, &rn), self.patches(admin_id, &rn));
                    (rn, i.unwrap_or_default(), p.unwrap_or_default())
                })
                .buffer_unordered(16)
                .collect::<Vec<_>>(),
        );

        let mut global_issues: Vec<GlobalIssueItem> = Vec::new();
        let mut global_patches: Vec<GlobalPatchItem> = Vec::new();
        for (rn, iss, pat) in per_repo {
            if let Some(repo_rec) = repos.iter_mut().find(|r| r.full_name == rn) {
                repo_rec.issues_count = iss.iter().filter(|i| i.state == "open").count() as u64;
                repo_rec.patches_count = pat
                    .iter()
                    .filter(|p| matches!(p.state.as_str(), "open" | "draft"))
                    .count() as u64;
            }
            for issue in iss {
                global_issues.push(GlobalIssueItem {
                    repo: rn.clone(),
                    issue,
                });
            }
            for patch in pat {
                global_patches.push(GlobalPatchItem {
                    repo: rn.clone(),
                    patch,
                });
            }
        }
        global_issues.sort_by(|a, b| b.issue.updated_at.cmp(&a.issue.updated_at));
        global_patches.sort_by(|a, b| b.patch.updated_at.cmp(&a.patch.updated_at));

        let known_hosts = self
            .state_dir
            .as_ref()
            .map(|dir| parse_known_hosts_file(&dir.join("mirror").join("known_hosts")))
            .unwrap_or_default();

        let snap = VecoAdminSnapshot {
            repos,
            star_users,
            watch_users,
            orgs,
            users,
            folders,
            issues: global_issues,
            patches: global_patches,
            known_hosts,
            radicle_online,
            radicle_status,
            readyz,
        };
        self.cache.put_json(KEY, &snap).await;
        snap
    }

    pub async fn overview(&self, caller: &Identity) -> BffResult<VecoOverview> {
        let admin_id = self.service_admin_identity(caller);
        let signed_in = caller.user.is_some();
        let need_whoami = caller
            .user
            .as_deref()
            .filter(|u| !u.is_empty())
            .is_some_and(|u| {
                !self
                    .seen_users
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(u)
            });

        let (snap, tokens_res, trash_res, _) = tokio::join!(
            self.load_admin_snapshot(caller, &admin_id),
            async {
                if signed_in {
                    self.call_json("GET", "/api/v1/veco/tokens", caller, None)
                        .await
                } else {
                    Ok(serde_json::json!([]))
                }
            },
            async {
                if signed_in {
                    self.call_json("GET", "/api/v1/veco/trash", caller, None)
                        .await
                } else {
                    Ok(serde_json::json!([]))
                }
            },
            async {
                if need_whoami
                    && let Some(u) = caller.user.as_deref()
                    && self
                        .call_json("GET", "/api/v1/veco/whoami", caller, None)
                        .await
                        .is_ok()
                {
                    self.seen_users
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(u.to_owned());
                }
            },
        );

        let is_admin = self.is_veco_admin(caller, &snap.users);
        let caller_user = caller.user.as_deref();
        let repos: Vec<GitRepoSummary> = snap
            .repos
            .into_iter()
            .filter(|r| can_read_repo(caller, is_admin, r, &snap.orgs))
            .map(|mut r| {
                let is_owner =
                    caller_user.is_some_and(|u| root_owner_of(&r.owner).eq_ignore_ascii_case(u));
                if !is_admin && !is_owner {
                    r.mirrors.clear();
                }
                if let Some(u) = caller_user {
                    if let Some(list) = snap.star_users.get(&r.full_name) {
                        r.starred = list.iter().any(|x| x.eq_ignore_ascii_case(u));
                    }
                    if let Some(list) = snap.watch_users.get(&r.full_name) {
                        r.watching = list.iter().any(|x| x.eq_ignore_ascii_case(u));
                    }
                }
                r
            })
            .collect();
        let visible_repos: HashSet<&str> = repos.iter().map(|r| r.full_name.as_str()).collect();
        let orgs: Vec<GitOrgSummary> = snap
            .orgs
            .into_iter()
            .filter_map(|mut o| {
                let is_member = caller_user
                    .is_some_and(|u| o.members.iter().any(|m| m.eq_ignore_ascii_case(u)));
                let vis = o.visibility.to_ascii_lowercase();
                let visible = is_admin
                    || is_member
                    || vis.is_empty()
                    || vis == "public"
                    || (vis == "limited" && signed_in);
                if !visible {
                    return None;
                }
                if !is_admin && !is_member {
                    o.members.clear();
                    o.teams.clear();
                }
                Some(o)
            })
            .collect();
        let folders: Vec<GitFolder> = if is_admin {
            snap.folders
        } else {
            let mut allowed_folders: HashSet<String> = HashSet::new();
            for r in &repos {
                for f in derive_folder_chain(&r.owner) {
                    allowed_folders.insert(f.full_path.to_ascii_lowercase());
                }
                if r.full_name.contains('/') {
                    allowed_folders.insert(r.full_name.trim_matches('/').to_ascii_lowercase());
                }
            }
            let visible_repo_set: HashSet<String> = repos
                .iter()
                .map(|r| r.full_name.trim_matches('/').to_ascii_lowercase())
                .collect();
            snap.folders
                .into_iter()
                .filter(|f| {
                    allowed_folders.contains(&f.full_path.to_ascii_lowercase())
                        || caller_user.is_some_and(|u| f.root.eq_ignore_ascii_case(u))
                })
                .map(|mut f| {
                    f.has_repo = visible_repo_set.contains(&f.full_path.to_ascii_lowercase());
                    f
                })
                .collect()
        };
        let issues: Vec<GlobalIssueItem> = snap
            .issues
            .into_iter()
            .filter(|i| visible_repos.contains(i.repo.as_str()))
            .collect();
        let patches: Vec<GlobalPatchItem> = snap
            .patches
            .into_iter()
            .filter(|p| visible_repos.contains(p.repo.as_str()))
            .collect();

        let users: Vec<GitUserSummary> = snap
            .users
            .into_iter()
            .map(|mut u| {
                let is_self = caller
                    .user
                    .as_deref()
                    .is_some_and(|cu| cu.eq_ignore_ascii_case(&u.username));
                if !is_admin && !is_self {
                    u.email.clear();
                    u.gpg_keys.clear();
                }
                u
            })
            .collect();

        let tokens: Vec<AccessTokenSummary> = arr_from(tokens_res.ok(), "tokens")
            .into_iter()
            .map(|t| AccessTokenSummary {
                id: s(&t, "id"),
                name: s(&t, "name"),
                prefix: s(&t, "prefix"),
                scopes: s_arr(t.get("scopes")),
                repos: t
                    .get("repos")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default(),
                created_at: s(&t, "created_at"),
                expires_at: t
                    .get("expires_at")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            })
            .collect();
        let trash = parse_trash_entries(trash_res.ok());

        let mut radicle_status = if is_admin {
            snap.radicle_status
        } else {
            self.call_json("GET", "/api/v1/veco/rad/status", caller, None)
                .await
                .map(|v| parse_radicle_global_status(&v))
                .unwrap_or_else(|_| snap.radicle_status)
        };
        if !is_admin {
            radicle_status.seeds.clear();
            radicle_status.followed_peers = 0;
            radicle_status.proxy = None;
            radicle_status.listen_addrs.clear();
            radicle_status.storage_bytes = 0;
            radicle_status.max_storage_bytes = None;
        }
        let known_hosts = if is_admin {
            snap.known_hosts
        } else {
            Vec::new()
        };

        Ok(VecoOverview {
            repos,
            orgs,
            users,
            folders,
            tokens,
            trash,
            issues,
            patches,
            known_hosts,
            radicle_online: snap.radicle_online,
            radicle_status,
            readyz: snap.readyz,
        })
    }

    pub async fn repo_summary(&self, caller: &Identity, repo: &str) -> BffResult<GitRepoSummary> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:summary:{actor}:{repo}");
        if let Some(cached) = self.cache.get_json::<GitRepoSummary>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let sum_path = format!("/api/v1/veco/repo/{enc}/-/summary");
        let br_path = format!("/api/v1/veco/repo/{enc}/-/branches");
        let tag_path = format!("/api/v1/veco/repo/{enc}/-/tags");
        let iss_path = format!("/api/v1/veco/repo/{enc}/-/issues");
        let pat_path = format!("/api/v1/veco/repo/{enc}/-/patches");
        let rel_path = format!("/api/v1/veco/repo/{enc}/-/releases");

        let (sum_res, br_res, tag_res, iss_res, pat_res, rel_res, book_res) = tokio::join!(
            self.call_json("GET", &sum_path, caller, None),
            self.call_json("GET", &br_path, caller, None),
            self.call_json("GET", &tag_path, caller, None),
            self.call_json("GET", &iss_path, caller, None),
            self.call_json("GET", &pat_path, caller, None),
            self.call_json("GET", &rel_path, caller, None),
            self.book(caller, repo, None),
        );

        let val = sum_res?;
        let mut summary = parse_repo_summary(val, caller.user.as_deref());
        let branches: Vec<String> = arr_from(br_res.ok(), "branches")
            .into_iter()
            .filter_map(|b| {
                b.as_str()
                    .map(str::to_owned)
                    .or_else(|| b.get("name").and_then(|n| n.as_str()).map(str::to_owned))
            })
            .collect();
        if !branches.is_empty() {
            summary.branches = branches;
        }
        let tags: Vec<String> = arr_from(tag_res.ok(), "tags")
            .into_iter()
            .filter_map(|t| {
                t.as_str()
                    .map(str::to_owned)
                    .or_else(|| t.get("name").and_then(|n| n.as_str()).map(str::to_owned))
            })
            .collect();
        if !tags.is_empty() {
            summary.tags = tags;
        }
        summary.issues_count = arr_from(iss_res.ok(), "issues")
            .into_iter()
            .filter(|i| s(i, "state") == "open")
            .count() as u64;
        summary.patches_count = arr_from(pat_res.ok(), "patches")
            .into_iter()
            .filter(|p| matches!(s(p, "state").as_str(), "open" | "draft"))
            .count() as u64;
        summary.releases_count = arr_from(rel_res.ok(), "releases").len() as u64;
        summary.has_book = book_res.ok().flatten().is_some();
        self.cache.put_json(cache_key, &summary).await;
        Ok(summary)
    }

    pub async fn create_repo(
        &self,
        caller: &Identity,
        req: &CreateRepoReq,
    ) -> BffResult<ActionResult> {
        let full_path = if let Some(cp) = req
            .container_path
            .as_deref()
            .map(|p| p.trim().trim_matches('/'))
            .filter(|p| !p.is_empty())
        {
            cp.to_owned()
        } else {
            let owner_clean = req.owner.trim().trim_matches('/');
            let name_clean = req.name.trim().trim_matches('/');
            if name_clean.is_empty() {
                owner_clean.to_owned()
            } else if owner_clean.is_empty() {
                name_clean.to_owned()
            } else {
                format!("{owner_clean}/{name_clean}")
            }
        };
        let mut payload = serde_json::Map::new();
        payload.insert("path".to_owned(), serde_json::json!(full_path));
        payload.insert("description".to_owned(), serde_json::json!(req.description));
        payload.insert("private".to_owned(), serde_json::json!(req.private));
        if let Some(tpl) = req
            .template
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            payload.insert("template".to_owned(), serde_json::json!(tpl));
        }
        if let Some(br) = req
            .default_branch
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            payload.insert("default_branch".to_owned(), serde_json::json!(br));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self
            .call_json("POST", "/api/v1/veco/repos", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("repository {full_path} created"),
            redirect: None,
        })
    }

    pub async fn create_user(
        &self,
        caller: &Identity,
        req: &CreateUserReq,
    ) -> BffResult<ActionResult> {
        let username = req.username.trim();
        if username.is_empty() {
            return Err(BffError::bad_request("username is required"));
        }
        let body = serde_json::json!({
            "username": username,
            "display_name": if req.display_name.trim().is_empty() { username } else { req.display_name.trim() },
            "email": req.email.trim(),
            "is_admin": req.is_admin,
        });
        let _ = self
            .call_json("POST", "/api/v1/veco/users", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("user {username} created"),
            redirect: None,
        })
    }

    pub async fn delete_user(&self, caller: &Identity, username: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/users/{}", encode_segment(username));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("user {username} deleted"),
            redirect: None,
        })
    }

    pub async fn create_folder(
        &self,
        caller: &Identity,
        req: &CreateFolderReq,
    ) -> BffResult<ActionResult> {
        let path = req.path.trim_matches('/');
        if !validate_namespace_path(path) {
            return Err(BffError::bad_request("invalid folder path"));
        }
        let body = serde_json::json!({ "path": path });
        let _ = self
            .call_json("POST", "/api/v1/veco/folders", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("folder {path} created"),
            redirect: None,
        })
    }

    pub async fn rename_folder(
        &self,
        caller: &Identity,
        req: &RenameFolderReq,
    ) -> BffResult<ActionResult> {
        let src = req.src.trim_matches('/');
        let dst = req.dst.trim_matches('/');
        if !validate_namespace_path(src) || !validate_namespace_path(dst) {
            return Err(BffError::bad_request("invalid folder path"));
        }
        let body = serde_json::json!({ "src": src, "dst": dst });
        let _ = self
            .call_json("POST", "/api/v1/veco/folders/mv", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("folder renamed to {dst}"),
            redirect: None,
        })
    }

    pub async fn delete_folder(&self, caller: &Identity, path: &str) -> BffResult<ActionResult> {
        let clean = path.trim_matches('/');
        if !validate_namespace_path(clean) {
            return Err(BffError::bad_request("invalid folder path"));
        }
        let url = format!("/api/v1/veco/folders?path={}", encode_segment(clean));
        let _ = self.call_json("DELETE", &url, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("folder {clean} deleted"),
            redirect: None,
        })
    }

    pub async fn create_org(
        &self,
        caller: &Identity,
        req: &CreateOrgReq,
    ) -> BffResult<ActionResult> {
        let body = serde_json::json!({
            "name": req.name.trim(),
            "display_name": if req.display_name.trim().is_empty() { req.name.trim() } else { req.display_name.trim() },
            "description": req.description.trim(),
        });
        let _ = self
            .call_json("POST", "/api/v1/veco/orgs", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("organization {} created", req.name.trim()),
            redirect: None,
        })
    }

    pub async fn update_org(
        &self,
        caller: &Identity,
        org: &str,
        req: &UpdateOrgReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/orgs/{}", encode_segment(org));
        let mut payload = serde_json::Map::new();
        if let Some(dn) = &req.display_name {
            payload.insert("display_name".to_owned(), serde_json::json!(dn.trim()));
        }
        if let Some(d) = &req.description {
            payload.insert("description".to_owned(), serde_json::json!(d.trim()));
        }
        if let Some(w) = &req.website {
            payload.insert("website".to_owned(), serde_json::json!(w.trim()));
        }
        if let Some(v) = &req.visibility {
            payload.insert("visibility".to_owned(), serde_json::json!(v.trim()));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("organization {org} updated"),
            redirect: None,
        })
    }

    pub async fn delete_org(&self, caller: &Identity, org: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/orgs/{}", encode_segment(org));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("organization {org} deleted"),
            redirect: None,
        })
    }

    pub async fn create_team(
        &self,
        caller: &Identity,
        org: &str,
        req: &CreateTeamReq,
    ) -> BffResult<ActionResult> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(BffError::bad_request("team name is required"));
        }
        let path = format!("/api/v1/veco/orgs/{}/teams", encode_segment(org));
        let body = serde_json::json!({ "name": name, "permission": req.permission });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("team {name} created in {org}"),
            redirect: None,
        })
    }

    pub async fn delete_team(
        &self,
        caller: &Identity,
        org: &str,
        team: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/orgs/{}/teams/{}",
            encode_segment(org),
            encode_segment(team)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("team {team} deleted"),
            redirect: None,
        })
    }

    pub async fn add_team_member(
        &self,
        caller: &Identity,
        org: &str,
        team: &str,
        req: &TeamMemberReq,
    ) -> BffResult<ActionResult> {
        let user = req.username.trim();
        if user.is_empty() {
            return Err(BffError::bad_request("username is required"));
        }
        let path = format!(
            "/api/v1/veco/orgs/{}/teams/{}/members",
            encode_segment(org),
            encode_segment(team)
        );
        let body = serde_json::json!({ "username": user });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("added {user} to team {team}"),
            redirect: None,
        })
    }

    pub async fn remove_team_member(
        &self,
        caller: &Identity,
        org: &str,
        team: &str,
        user: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/orgs/{}/teams/{}/members/{}",
            encode_segment(org),
            encode_segment(team),
            encode_segment(user)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("removed {user} from team {team}"),
            redirect: None,
        })
    }

    pub async fn add_org_member(
        &self,
        caller: &Identity,
        org: &str,
        req: &OrgMemberReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/orgs/{}/members", encode_segment(org));
        let body = serde_json::json!({ "username": req.username.trim(), "role": req.role });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("added {} to {org}", req.username.trim()),
            redirect: None,
        })
    }

    pub async fn remove_org_member(
        &self,
        caller: &Identity,
        org: &str,
        user: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/orgs/{}/members/{}",
            encode_segment(org),
            encode_segment(user)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("removed {user} from {org}"),
            redirect: None,
        })
    }

    pub async fn toggle_star(
        &self,
        caller: &Identity,
        repo: &str,
        starred: bool,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/star", encode_path_segments(repo));
        let body = serde_json::json!({ "starred": starred });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if starred { "starred" } else { "unstarred" }.to_owned(),
            redirect: None,
        })
    }

    pub async fn toggle_watch(
        &self,
        caller: &Identity,
        repo: &str,
        watching: bool,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/watch", encode_path_segments(repo));
        let body = serde_json::json!({ "watching": watching });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if watching { "watching" } else { "unwatched" }.to_owned(),
            redirect: None,
        })
    }

    pub async fn fork_repo(
        &self,
        caller: &Identity,
        repo: &str,
        req: &ForkRepoReq,
    ) -> BffResult<ActionResult> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let name = repo.rsplit('/').next().unwrap_or(repo);
        let dst = req
            .dst
            .as_deref()
            .map(|d| d.trim().trim_matches('/').to_owned())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| format!("{user}/{name}"));
        if !validate_namespace_path(&dst) {
            return Err(BffError::bad_request("invalid fork destination path"));
        }
        let path = format!("/api/v1/veco/repo/{}/-/fork", encode_path_segments(repo));
        let body = serde_json::json!({ "dst": dst, "private": req.private });
        let _ = self
            .call_json_long("POST", &path, caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("forked to {dst}"),
            redirect: None,
        })
    }

    pub async fn sync_fork(&self, caller: &Identity, repo: &str) -> BffResult<ActionResult> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/sync-fork",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({});
        let _ = self
            .call_json_long("POST", &path, caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("synced fork {repo} with upstream"),
            redirect: None,
        })
    }

    pub async fn move_repo(
        &self,
        caller: &Identity,
        repo: &str,
        req: &MoveRepoReq,
    ) -> BffResult<ActionResult> {
        let dst = req.dst.trim_matches('/');
        if !validate_namespace_path(dst) {
            return Err(BffError::bad_request("invalid destination path"));
        }
        let path = format!("/api/v1/veco/repo/{}/-/mv", encode_path_segments(repo));
        let body = serde_json::json!({ "dst": dst });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("moved repository to {dst}"),
            redirect: None,
        })
    }

    pub async fn trash_repo(&self, caller: &Identity, repo: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/trash", encode_path_segments(repo));
        let body = serde_json::json!({});
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("repository {repo} moved to trash"),
            redirect: None,
        })
    }

    pub async fn update_repo_settings(
        &self,
        caller: &Identity,
        repo: &str,
        req: &UpdateRepoReq,
    ) -> BffResult<ActionResult> {
        let enc = encode_path_segments(repo);
        let mut payload = serde_json::Map::new();
        if let Some(d) = &req.description {
            payload.insert("description".to_owned(), serde_json::json!(d));
        }
        if let Some(w) = &req.website {
            payload.insert("website".to_owned(), serde_json::json!(w));
        }
        if let Some(b) = &req.default_branch {
            payload.insert("default_branch".to_owned(), serde_json::json!(b));
        }
        if let Some(p) = req.private {
            payload.insert("private".to_owned(), serde_json::json!(p));
        }
        if let Some(t) = &req.topics {
            payload.insert("topics".to_owned(), serde_json::json!(t));
        }
        if !payload.is_empty() {
            let path = format!("/api/v1/veco/repo/{enc}/-/settings");
            let val = serde_json::Value::Object(payload);
            let _ = self.call_json("POST", &path, caller, Some(&val)).await?;
        }
        if let Some(archived) = req.archived {
            let path = format!("/api/v1/veco/repo/{enc}/-/archive-toggle");
            let body = serde_json::json!({ "archived": archived });
            let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        }
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: "repository settings updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn create_branch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateBranchReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/branch", encode_path_segments(repo));
        let body = serde_json::json!({ "name": req.name.trim(), "target": req.target.trim() });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("branch {} created", req.name.trim()),
            redirect: None,
        })
    }

    pub async fn delete_branch(
        &self,
        caller: &Identity,
        repo: &str,
        branch: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/branch?rev={}",
            encode_path_segments(repo),
            encode_segment(branch)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("branch {branch} deleted"),
            redirect: None,
        })
    }

    pub async fn save_file(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SaveFileReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/file", encode_path_segments(repo));
        let body = serde_json::json!({
            "branch": req.branch,
            "path": req.path.trim_start_matches('/'),
            "content": req.content,
            "message": req.message,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("committed {}", req.path),
            redirect: None,
        })
    }

    pub async fn delete_file(
        &self,
        caller: &Identity,
        repo: &str,
        req: &DeleteFileReq,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/file?rev={}&path={}",
            encode_path_segments(repo),
            encode_segment(&req.branch),
            encode_segment(req.path.trim_start_matches('/'))
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("deleted {}", req.path),
            redirect: None,
        })
    }

    pub async fn archive(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: &str,
        format: &str,
    ) -> BffResult<Bytes> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/archive?rev={}&format={}",
            encode_path_segments(repo),
            encode_segment(git_ref),
            encode_segment(format)
        );
        self.call_bytes("GET", &path, caller, None, None).await
    }

    pub async fn tree(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        subpath: &str,
    ) -> BffResult<RepoTreeView> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:tree:{actor}:{repo}:{r}:{subpath}");
        if let Some(cached) = self.cache.get_json::<RepoTreeView>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let mut path = format!("/api/v1/veco/repo/{enc}/-/tree?rev={}", encode_segment(r));
        if !subpath.is_empty() {
            path.push_str("&path=");
            path.push_str(&encode_segment(subpath));
        }
        let commits_path = format!(
            "/api/v1/veco/repo/{enc}/-/commits?rev={}&limit=1",
            encode_segment(r)
        );
        let (tree_res, commit_res) = tokio::join!(
            self.call_json("GET", &path, caller, None),
            self.call_json("GET", &commits_path, caller, None),
        );
        let val = tree_res?;
        let latest_commit = arr_from(commit_res.ok(), "commits")
            .into_iter()
            .next()
            .map(parse_commit);

        let mut entries: Vec<TreeEntry> = arr_from(Some(val), "entries")
            .into_iter()
            .map(|e| TreeEntry {
                name: s(&e, "name"),
                path: s(&e, "path"),
                kind: s(&e, "kind"),
                size: e.get("size").and_then(|n| n.as_u64()).unwrap_or(0),
                oid: s(&e, "oid"),
                last_commit_sha: latest_commit
                    .as_ref()
                    .map(|c| c.sha.clone())
                    .unwrap_or_default(),
                last_commit_msg: latest_commit
                    .as_ref()
                    .map(|c| c.message.clone())
                    .unwrap_or_default(),
                last_commit_at: latest_commit
                    .as_ref()
                    .map(|c| c.date.clone())
                    .unwrap_or_default(),
                last_author: latest_commit
                    .as_ref()
                    .map(|c| c.author.clone())
                    .unwrap_or_default(),
            })
            .collect();
        // Directories first, then files alphabetically
        entries.sort_by(|a, b| {
            let a_dir = a.kind == "tree";
            let b_dir = b.kind == "tree";
            b_dir.cmp(&a_dir).then_with(|| a.name.cmp(&b.name))
        });

        let mut documents = crate::protocol::repo_documents(&entries);
        if subpath.is_empty() {
            let discover = |dir: &'static str| {
                let present = entries.iter().any(|e| e.kind == "tree" && e.name == dir);
                let url = format!(
                    "/api/v1/veco/repo/{enc}/-/tree?rev={}&path={dir}",
                    encode_segment(r)
                );
                async move {
                    if !present {
                        return Vec::new();
                    }
                    let listing = self.call_json("GET", &url, caller, None).await.ok();
                    let children: Vec<_> = arr_from(listing, "entries")
                        .iter()
                        .map(|e| TreeEntry {
                            name: s(e, "name"),
                            kind: s(e, "kind"),
                            path: format!("{dir}/{}", s(e, "name")),
                            ..Default::default()
                        })
                        .collect();
                    crate::protocol::repo_documents(&children)
                }
            };
            let (community, docs) = tokio::join!(discover(".github"), discover("docs"));
            crate::protocol::merge_documents(&mut documents, ".github", community);
            crate::protocol::merge_documents(&mut documents, "docs", docs);
        }
        let readme = documents
            .iter()
            .find(|doc| doc.label == "README")
            .map(|doc| doc.path.clone());
        let (readme_name, readme_html) = if let Some(file) = readme {
            let blob_url = format!(
                "/api/v1/veco/repo/{enc}/-/blob?rev={}&path={}",
                encode_segment(r),
                encode_segment(&file)
            );
            let html = self
                .call_json("GET", &blob_url, caller, None)
                .await
                .ok()
                .and_then(|bv| {
                    if bv
                        .get("is_binary")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false)
                    {
                        return None;
                    }
                    let text = bv
                        .get("content")
                        .or_else(|| bv.get("text"))
                        .and_then(|v| v.as_str())?;
                    let ctx = MarkdownRenderCtx {
                        repo: Some(repo),
                        git_ref: Some(r),
                        directories: &entries
                            .iter()
                            .filter(|e| e.kind == "tree")
                            .map(|e| e.path.as_str())
                            .collect::<Vec<_>>(),
                        current_dir: file.rsplit_once('/').map_or("", |(dir, _)| dir),
                        ..Default::default()
                    };
                    Some(
                        crate::markdown::render_document(&file, text, &ctx)
                            .unwrap_or_else(|| format!("<pre>{}</pre>", html_escape(text))),
                    )
                });
            let name = if subpath.is_empty() {
                file
            } else {
                file.rsplit('/').next().unwrap_or(&file).to_owned()
            };
            (Some(name), html)
        } else {
            (None, None)
        };

        let view = RepoTreeView {
            repo: repo.to_owned(),
            git_ref: r.to_owned(),
            path: subpath.to_owned(),
            entries,
            latest_commit,
            readme_name,
            readme_html,
            documents,
        };
        self.cache.put_json(cache_key, &view).await;
        Ok(view)
    }

    /// Loads a file blob with caller-scoped cached Markdown rendering or `syntect` highlighting.
    pub async fn blob(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        file_path: &str,
    ) -> BffResult<RepoBlobView> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:blob:{actor}:{repo}:{r}:{file_path}");
        if let Some(cached) = self.cache.get_json::<RepoBlobView>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let path = format!(
            "/api/v1/veco/repo/{enc}/-/blob?rev={}&path={}",
            encode_segment(r),
            encode_segment(file_path)
        );
        let commits_path = format!(
            "/api/v1/veco/repo/{enc}/-/commits?rev={}&limit=1",
            encode_segment(r)
        );
        let (blob_res, commit_res) = tokio::join!(
            self.call_json("GET", &path, caller, None),
            self.call_json("GET", &commits_path, caller, None),
        );
        let val = blob_res?;
        let last_commit = arr_from(commit_res.ok(), "commits")
            .into_iter()
            .next()
            .map(parse_commit);

        let is_binary = val
            .get("is_binary")
            .and_then(|b| b.as_bool())
            .unwrap_or(false);
        let raw_text = val
            .get("content")
            .or_else(|| val.get("text"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let size = val
            .get("size")
            .and_then(|n| n.as_u64())
            .unwrap_or_else(|| raw_text.as_ref().map(|t| t.len() as u64).unwrap_or(0));

        let (markdown_html, highlighted_html) = if !is_binary && let Some(ref text) = raw_text {
            let ctx = MarkdownRenderCtx {
                repo: Some(repo),
                git_ref: Some(r),
                current_dir: file_path.rsplit_once('/').map_or("", |(d, _)| d),
                ..Default::default()
            };
            (
                crate::markdown::render_document(file_path, text, &ctx),
                Some(highlight_code_html(file_path, text)),
            )
        } else {
            (None, None)
        };

        let view = RepoBlobView {
            repo: repo.to_owned(),
            git_ref: r.to_owned(),
            path: file_path.to_owned(),
            size,
            is_binary,
            raw_text,
            highlighted_html,
            markdown_html,
            last_commit,
        };
        self.cache.put_json(cache_key, &view).await;
        Ok(view)
    }

    pub async fn files_list(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<Vec<String>> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:files:{actor}:{repo}:{r}");
        if let Some(cached) = self.cache.get_json::<Vec<String>>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let mut files: Vec<String> = Vec::new();
        let mut queue: Vec<(String, usize)> = vec![(String::new(), 0)];
        let max_files = 4000usize;

        let enc_ref = enc.as_str();
        while !queue.is_empty() && files.len() < max_files {
            let batch: Vec<(String, usize)> = queue.drain(..queue.len().min(16)).collect();
            let fetched: Vec<(Vec<serde_json::Value>, usize)> = stream::iter(batch)
                .map(|(dir, depth)| async move {
                    if depth > 10 {
                        return (Vec::new(), depth);
                    }
                    let mut url = format!(
                        "/api/v1/veco/repo/{enc_ref}/-/tree?rev={}",
                        encode_segment(r)
                    );
                    if !dir.is_empty() {
                        url.push_str("&path=");
                        url.push_str(&encode_segment(&dir));
                    }
                    let entries = arr_from(
                        self.call_json("GET", &url, caller, None).await.ok(),
                        "entries",
                    );
                    (entries, depth)
                })
                .buffer_unordered(16)
                .collect()
                .await;
            for (entries, depth) in fetched {
                for e in entries {
                    if files.len() >= max_files {
                        break;
                    }
                    let kind = s(&e, "kind");
                    let path = s(&e, "path");
                    if path.is_empty() {
                        continue;
                    }
                    if kind == "tree" {
                        if depth < 10 {
                            queue.push((path, depth + 1));
                        }
                    } else {
                        files.push(path);
                    }
                }
            }
        }
        files.sort();
        files.dedup();
        self.cache.put_json(cache_key, &files).await;
        Ok(files)
    }

    pub async fn raw_file(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        file_path: &str,
    ) -> BffResult<(Bytes, String)> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let enc = encode_path_segments(repo);
        let raw_url = format!(
            "/api/v1/veco/repo/{enc}/-/raw?rev={}&path={}",
            encode_segment(r),
            encode_segment(file_path)
        );
        if let Ok(bytes) = self.call_bytes("GET", &raw_url, caller, None, None).await {
            return Ok((bytes, content_type_for_path(file_path).to_owned()));
        }
        let blob = self.blob(caller, repo, Some(r), file_path).await?;
        let text = blob.raw_text.unwrap_or_default();
        Ok((
            Bytes::from(text.into_bytes()),
            content_type_for_path(file_path).to_owned(),
        ))
    }

    pub async fn rss_feed(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<String> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let (commits_res, releases_res) = tokio::join!(
            self.commits(caller, repo, git_ref),
            self.releases(caller, repo),
        );
        let commits = commits_res.unwrap_or_default();
        let releases = releases_res.unwrap_or_default();
        let ref_label = git_ref.unwrap_or("HEAD");
        let title = xml_escape(&format!("{repo} ({ref_label})"));
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<rss version=\"2.0\">\n<channel>\n");
        out.push_str(&format!("<title>{title}</title>\n"));
        out.push_str(&format!(
            "<description>Recent commits and releases for {}</description>\n",
            xml_escape(repo)
        ));
        for rel in releases.into_iter().take(10) {
            out.push_str("<item>\n");
            out.push_str(&format!(
                "<title>Release {}: {}</title>\n",
                xml_escape(&rel.tag_name),
                xml_escape(&rel.title)
            ));
            out.push_str(&format!(
                "<guid isPermaLink=\"false\">release:{}:{}</guid>\n",
                xml_escape(repo),
                xml_escape(&rel.tag_name)
            ));
            if !rel.published_at.is_empty() {
                out.push_str(&format!(
                    "<pubDate>{}</pubDate>\n",
                    xml_escape(&rel.published_at)
                ));
            }
            out.push_str(&format!(
                "<description>{}</description>\n",
                xml_escape(&rel.body)
            ));
            out.push_str("</item>\n");
        }
        for c in commits.into_iter().take(30) {
            out.push_str("<item>\n");
            out.push_str(&format!(
                "<title>{}: {}</title>\n",
                xml_escape(&c.short_sha),
                xml_escape(&c.message)
            ));
            out.push_str(&format!(
                "<guid isPermaLink=\"false\">commit:{}:{}</guid>\n",
                xml_escape(repo),
                xml_escape(&c.sha)
            ));
            if !c.author.is_empty() {
                out.push_str(&format!("<author>{}</author>\n", xml_escape(&c.author)));
            }
            if !c.date.is_empty() {
                out.push_str(&format!("<pubDate>{}</pubDate>\n", xml_escape(&c.date)));
            }
            out.push_str(&format!(
                "<description>{}</description>\n",
                xml_escape(&c.body)
            ));
            out.push_str("</item>\n");
        }
        out.push_str("</channel>\n</rss>\n");
        Ok(out)
    }

    async fn fetch_blob_text_raw(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: &str,
        file_path: &str,
    ) -> Option<String> {
        let enc = encode_path_segments(repo);
        let url = format!(
            "/api/v1/veco/repo/{enc}/-/blob?rev={}&path={}",
            encode_segment(git_ref),
            encode_segment(file_path)
        );
        let val = self.call_json("GET", &url, caller, None).await.ok()?;
        if val
            .get("is_binary")
            .and_then(|b| b.as_bool())
            .unwrap_or(false)
        {
            return None;
        }
        val.get("content")
            .or_else(|| val.get("text"))
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    }

    async fn expand_book_includes(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: &str,
        chapter_dir: &str,
        src: &str,
    ) -> String {
        let mut include_targets: Vec<(usize, String, Option<usize>, Option<usize>)> = Vec::new();
        let lines: Vec<&str> = src.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            if include_targets.len() >= 12 {
                break;
            }
            if let Some((rel, start, end)) = parse_include_directive(line) {
                let resolved = normalize_relative_path(chapter_dir, &rel);
                if !resolved.is_empty() {
                    include_targets.push((idx, resolved, start, end));
                }
            }
        }
        if include_targets.is_empty() {
            return src.to_owned();
        }
        let fetched: Vec<(usize, Option<String>)> = stream::iter(include_targets)
            .map(|(idx, resolved, start, end)| async move {
                let text = self
                    .fetch_blob_text_raw(caller, repo, git_ref, &resolved)
                    .await
                    .map(|raw| slice_included_lines(&raw, start, end));
                (idx, text)
            })
            .buffer_unordered(8)
            .collect()
            .await;
        let replacements: HashMap<usize, String> = fetched
            .into_iter()
            .filter_map(|(i, t)| t.map(|s| (i, s)))
            .collect();
        let mut out = String::with_capacity(src.len() + 256);
        for (idx, line) in lines.iter().enumerate() {
            if let Some(rep) = replacements.get(&idx) {
                out.push_str(rep);
            } else {
                out.push_str(line);
            }
            out.push('\n');
        }
        out
    }

    pub async fn book(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<Option<RepoBook>> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:book:{actor}:{repo}:{r}");
        if let Some(cached) = self.cache.get_json::<Option<RepoBook>>(&cache_key).await {
            return Ok(cached);
        }
        let manifest_candidates = [
            ("book/book.toml", "book/src", "mdbook"),
            ("book.toml", "src", "mdbook"),
            ("docs/book.toml", "docs/src", "mdbook"),
            ("docs/docs.toml", "docs", "docs"),
            ("wiki/wiki.toml", "wiki", "wiki"),
        ];
        let (m0, m1, m2, m3, m4) = tokio::join!(
            self.fetch_blob_text_raw(caller, repo, r, manifest_candidates[0].0),
            self.fetch_blob_text_raw(caller, repo, r, manifest_candidates[1].0),
            self.fetch_blob_text_raw(caller, repo, r, manifest_candidates[2].0),
            self.fetch_blob_text_raw(caller, repo, r, manifest_candidates[3].0),
            self.fetch_blob_text_raw(caller, repo, r, manifest_candidates[4].0),
        );
        let mut detected: Option<RepoBook> = None;
        for ((manifest_path, default_src, kind), manifest_opt) in
            manifest_candidates.into_iter().zip([m0, m1, m2, m3, m4])
        {
            let Some(manifest_text) = manifest_opt else {
                continue;
            };
            let manifest_dir = manifest_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let title = parse_simple_toml_string(&manifest_text, "title")
                .unwrap_or_else(|| "Documentation".to_owned());
            let description =
                parse_simple_toml_string(&manifest_text, "description").unwrap_or_default();
            let authors = parse_simple_toml_string_array(&manifest_text, "authors");
            let language = parse_simple_toml_string(&manifest_text, "language")
                .unwrap_or_else(|| "en".to_owned());
            let src_dir = parse_simple_toml_string(&manifest_text, "src")
                .map(|s| join_posix(manifest_dir, &s))
                .unwrap_or_else(|| default_src.to_owned());
            let summary_name = parse_simple_toml_string(&manifest_text, "summary")
                .unwrap_or_else(|| "SUMMARY.md".to_owned());
            let primary_summary = join_posix(&src_dir, &summary_name);
            let fallback_summary = join_posix(manifest_dir, &summary_name);

            let (resolved_src, summary_text) = if let Some(txt) = self
                .fetch_blob_text_raw(caller, repo, r, &primary_summary)
                .await
            {
                (src_dir, txt)
            } else if fallback_summary != primary_summary
                && let Some(txt) = self
                    .fetch_blob_text_raw(caller, repo, r, &fallback_summary)
                    .await
            {
                (manifest_dir.to_owned(), txt)
            } else {
                continue;
            };

            let items = parse_summary_md(&summary_text, &resolved_src);
            let mut flat = Vec::new();
            flatten_book_items(&items, 0, &mut flat);
            if !items.is_empty() && !flat.is_empty() {
                detected = Some(RepoBook {
                    title,
                    description,
                    authors,
                    language,
                    source_kind: kind.to_owned(),
                    manifest_path: manifest_path.to_owned(),
                    src_dir: resolved_src,
                    items,
                    flat,
                });
                break;
            }
        }

        if detected.is_none() {
            let summary_fallbacks = [
                ("book/src/SUMMARY.md", "book/src", "mdbook"),
                ("book/SUMMARY.md", "book", "mdbook"),
                ("docs/SUMMARY.md", "docs", "docs"),
                ("wiki/SUMMARY.md", "wiki", "wiki"),
            ];
            let (s0, s1, s2, s3) = tokio::join!(
                self.fetch_blob_text_raw(caller, repo, r, summary_fallbacks[0].0),
                self.fetch_blob_text_raw(caller, repo, r, summary_fallbacks[1].0),
                self.fetch_blob_text_raw(caller, repo, r, summary_fallbacks[2].0),
                self.fetch_blob_text_raw(caller, repo, r, summary_fallbacks[3].0),
            );
            for ((sum_path, src_dir, kind), txt_opt) in
                summary_fallbacks.into_iter().zip([s0, s1, s2, s3])
            {
                let Some(summary_text) = txt_opt else {
                    continue;
                };
                let items = parse_summary_md(&summary_text, src_dir);
                let mut flat = Vec::new();
                flatten_book_items(&items, 0, &mut flat);
                if !items.is_empty() && !flat.is_empty() {
                    let repo_leaf = repo.rsplit('/').next().unwrap_or("Documentation");
                    detected = Some(RepoBook {
                        title: format!("{repo_leaf} Docs"),
                        description: String::new(),
                        authors: Vec::new(),
                        language: "en".to_owned(),
                        source_kind: kind.to_owned(),
                        manifest_path: sum_path.to_owned(),
                        src_dir: src_dir.to_owned(),
                        items,
                        flat,
                    });
                    break;
                }
            }
        }

        self.cache.put_json(cache_key, &detected).await;
        Ok(detected)
    }

    pub async fn book_chapter(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        slug: &str,
    ) -> BffResult<RepoBookChapter> {
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:bookch:{actor}:{repo}:{r}:{slug}");
        if let Some(cached) = self.cache.get_json::<RepoBookChapter>(&cache_key).await {
            return Ok(cached);
        }
        let book = self
            .book(caller, repo, git_ref)
            .await?
            .ok_or_else(|| BffError::not_found("repository has no documentation book"))?;
        let entry = book
            .flat
            .iter()
            .find(|e| e.slug == slug)
            .or_else(|| book.flat.first())
            .ok_or_else(|| BffError::not_found("book chapter not found"))?;
        let raw_text = self
            .fetch_blob_text_raw(caller, repo, r, &entry.path)
            .await
            .ok_or_else(|| BffError::not_found("book chapter file not found"))?;
        let chapter_dir = entry.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let expanded = self
            .expand_book_includes(caller, repo, r, chapter_dir, &raw_text)
            .await;
        let book_paths: HashMap<String, String> = book
            .flat
            .iter()
            .map(|e| (e.path.to_ascii_lowercase(), e.slug.clone()))
            .collect();
        let ctx = MarkdownRenderCtx {
            repo: Some(repo),
            git_ref: Some(r),
            current_dir: chapter_dir,
            book_paths: &book_paths,
            ..Default::default()
        };
        let rendered = render_markdown_rich(&expanded, &ctx);
        let breadcrumbs = find_book_breadcrumbs(&book.items, &entry.slug);
        let ch = RepoBookChapter {
            slug: entry.slug.clone(),
            title: entry.title.clone(),
            path: entry.path.clone(),
            html: rendered.html,
            headings: rendered.headings,
            breadcrumbs,
            reading_mins: rendered.reading_mins,
            word_count: rendered.word_count,
            raw_markdown: raw_text,
        };
        self.cache.put_json(cache_key, &ch).await;
        Ok(ch)
    }

    pub async fn book_search(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        query: &str,
    ) -> BffResult<Vec<BookSearchHit>> {
        let q = query.trim();
        if q.len() < 2 {
            return Ok(Vec::new());
        }
        let r = git_ref.unwrap_or("HEAD");
        let Some(book) = self.book(caller, repo, git_ref).await? else {
            return Ok(Vec::new());
        };
        let q_low = q.to_ascii_lowercase();
        let entries: Vec<BookFlatEntry> = book.flat.into_iter().take(60).collect();
        let matches: Vec<Option<BookSearchHit>> = stream::iter(entries)
            .map(|entry| {
                let q_low = q_low.clone();
                async move {
                    let text = self
                        .fetch_blob_text_raw(caller, repo, r, &entry.path)
                        .await
                        .unwrap_or_default();
                    let title_hit = entry.title.to_ascii_lowercase().contains(&q_low);
                    let mut best_heading: Option<String> = None;
                    let mut current_heading: Option<String> = None;
                    let mut snippet: Option<String> = None;
                    for line in text.lines() {
                        let t = line.trim();
                        if t.starts_with('#') {
                            let htxt = t.trim_start_matches('#').trim();
                            let hid = crate::markdown::slugify_heading(htxt);
                            current_heading = Some(hid.clone());
                            if htxt.to_ascii_lowercase().contains(&q_low) && snippet.is_none() {
                                best_heading = Some(hid);
                                snippet = Some(htxt.chars().take(160).collect());
                            }
                        } else if snippet.is_none() && t.to_ascii_lowercase().contains(&q_low) {
                            best_heading = current_heading.clone();
                            snippet = Some(t.chars().take(180).collect());
                        }
                    }
                    if title_hit || snippet.is_some() {
                        let snip = snippet.unwrap_or_else(|| {
                            text.lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty() && !l.starts_with('#'))
                                .unwrap_or(&entry.path)
                                .chars()
                                .take(160)
                                .collect()
                        });
                        Some(BookSearchHit {
                            slug: entry.slug,
                            title: entry.title,
                            path: entry.path,
                            snippet: snip,
                            heading_id: best_heading,
                        })
                    } else {
                        None
                    }
                }
            })
            .buffer_unordered(16)
            .collect()
            .await;
        Ok(matches.into_iter().flatten().take(25).collect())
    }

    pub async fn markdown_preview(
        &self,
        _caller: &Identity,
        req: &MarkdownPreviewReq,
    ) -> BffResult<MarkdownPreviewResp> {
        let empty = HashMap::new();
        let ctx = MarkdownRenderCtx {
            repo: req.repo.as_deref(),
            git_ref: req.git_ref.as_deref(),
            current_dir: req.current_dir.as_deref().unwrap_or(""),
            book_paths: &empty,
            ..Default::default()
        };
        let rendered = render_markdown_rich(&req.content, &ctx);
        Ok(MarkdownPreviewResp {
            html: rendered.html,
            headings: rendered.headings,
            word_count: rendered.word_count,
            reading_mins: rendered.reading_mins,
        })
    }

    pub async fn graph(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        limit: Option<usize>,
        revset: Option<&str>,
    ) -> BffResult<Vec<GraphCommitItem>> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let lim = limit.unwrap_or(100).clamp(1, 300);
        let rs_clean = revset.map(str::trim).filter(|s| !s.is_empty());
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!(
            "veco:graph:{actor}:{repo}:{}:{lim}:{}",
            git_ref.unwrap_or(""),
            rs_clean.unwrap_or("")
        );
        if let Some(cached) = self
            .cache
            .get_json::<Vec<GraphCommitItem>>(&cache_key)
            .await
        {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let effective_ref = if rs_clean.is_some() {
            Some("all")
        } else {
            git_ref.map(str::trim).filter(|s| !s.is_empty())
        };
        let mut path = format!("/api/v1/veco/repo/{enc}/-/graph?limit={lim}");
        if let Some(r) = effective_ref {
            path.push_str("&rev=");
            path.push_str(&encode_segment(r));
        }
        if let Some(rs) = rs_clean {
            path.push_str("&revset=");
            path.push_str(&encode_segment(rs));
        }
        let out: Vec<GraphCommitItem> = match self.call_json("GET", &path, caller, None).await {
            Ok(val) => arr_from(Some(val), "commits")
                .into_iter()
                .map(parse_graph_commit)
                .collect(),
            Err(err) if rs_clean.is_some() => return Err(err),
            Err(_) => self
                .commits_filtered(caller, repo, git_ref, None, None, Some(lim))
                .await?
                .into_iter()
                .map(|c| GraphCommitItem {
                    sha: c.sha,
                    short_sha: c.short_sha,
                    message: c.message,
                    author: c.author,
                    email: String::new(),
                    date: c.date,
                    parents: c.parents,
                    refs: Vec::new(),
                    change_id: c.change_id,
                    change_id_prefix_len: c.change_id_prefix_len,
                    is_empty: c.is_empty,
                    has_conflict: c.has_conflict,
                    divergent: c.divergent,
                })
                .collect(),
        };
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn symbols(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        file_path: &str,
    ) -> BffResult<Vec<SymbolItem>> {
        if !validate_namespace_path(repo) || file_path.trim().is_empty() {
            return Ok(Vec::new());
        }
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:sym:{actor}:{repo}:{r}:{file_path}");
        if let Some(cached) = self.cache.get_json::<Vec<SymbolItem>>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let path = format!(
            "/api/v1/veco/repo/{enc}/-/symbols?rev={}&path={}",
            encode_segment(r),
            encode_segment(file_path)
        );
        let Ok(val) = self.call_json("GET", &path, caller, None).await else {
            return Ok(Vec::new());
        };
        let out: Vec<SymbolItem> = arr_from(Some(val), "symbols")
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn treemap(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<TreemapResponse> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:treemap:{actor}:{repo}:{r}");
        if let Some(cached) = self.cache.get_json::<TreemapResponse>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let path = format!(
            "/api/v1/veco/repo/{enc}/-/treemap?rev={}",
            encode_segment(r)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        let resp: TreemapResponse = serde_json::from_value(val).unwrap_or_default();
        self.cache.put_json(cache_key, &resp).await;
        Ok(resp)
    }

    pub async fn pulse(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        days: Option<u32>,
    ) -> BffResult<RepoPulse> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let d = days.unwrap_or(365).clamp(7, 365);
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:pulse:{actor}:{repo}:{r}:{d}");
        if let Some(cached) = self.cache.get_json::<RepoPulse>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let path = format!(
            "/api/v1/veco/repo/{enc}/-/pulse?rev={}&days={d}",
            encode_segment(r)
        );
        let Ok(val) = self.call_json("GET", &path, caller, None).await else {
            return Ok(RepoPulse::default());
        };
        let resp: RepoPulse = serde_json::from_value(val).unwrap_or_default();
        self.cache.put_json(cache_key, &resp).await;
        Ok(resp)
    }

    pub async fn activity_heatmap(
        &self,
        caller: &Identity,
        owner: Option<&str>,
        days: Option<u32>,
    ) -> BffResult<Vec<DailyCount>> {
        let d = days.unwrap_or(365).clamp(7, 365);
        let ow = owner.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:heatmap:{actor}:{ow}:{d}");
        if let Some(cached) = self.cache.get_json::<Vec<DailyCount>>(&cache_key).await {
            return Ok(cached);
        }
        let mut path = format!("/api/v1/veco/activity/heatmap?days={d}");
        if !ow.is_empty() {
            path.push_str("&public_only=true&owner=");
            path.push_str(&encode_segment(ow));
        }
        let Ok(val) = self.call_json("GET", &path, caller, None).await else {
            return Ok(Vec::new());
        };
        let daily: Vec<DailyCount> = arr_from(Some(val), "daily")
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        self.cache.put_json(cache_key, &daily).await;
        Ok(daily)
    }

    pub async fn ecosystem(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<RepoEcosystemView> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let r = git_ref.unwrap_or("HEAD");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:eco:{actor}:{repo}:{r}");
        if let Some(cached) = self.cache.get_json::<RepoEcosystemView>(&cache_key).await {
            return Ok(cached);
        }
        let (fnix_opt, flock_opt, cast_runs, bank_pins) = tokio::join!(
            self.fetch_blob_text_raw(caller, repo, r, "flake.nix"),
            self.fetch_blob_text_raw(caller, repo, r, "flake.lock"),
            self.fetch_cast_runs_for_repo(repo),
            self.fetch_bank_pins_for_repo(repo),
        );
        let flake = if fnix_opt.is_some() || flock_opt.is_some() {
            Some(parse_flake_info(fnix_opt.as_deref(), flock_opt.as_deref()))
        } else {
            None
        };
        let view = RepoEcosystemView {
            flake,
            cast_runs,
            bank_pins,
        };
        self.cache.put_json(cache_key, &view).await;
        Ok(view)
    }

    async fn fetch_cast_runs_for_repo(&self, repo: &str) -> Vec<CastRunSummary> {
        let base =
            env_str("VECO_CAST_URL").unwrap_or_else(|| "https://cast.bresilla.com".to_owned());
        let base = base.trim_end_matches('/');
        let cache_key = "veco:ext:cast_overview";
        let raw_val = if let Some(v) = self.cache.get_json::<serde_json::Value>(cache_key).await {
            v
        } else {
            let url = format!("{base}/bff/v1/cast/overview");
            let Ok(resp) = self
                .http
                .get(&url)
                .timeout(Duration::from_secs(3))
                .send()
                .await
            else {
                return Vec::new();
            };
            let Ok(v) = resp.json::<serde_json::Value>().await else {
                return Vec::new();
            };
            self.cache.put_json(cache_key, &v).await;
            v
        };
        let repo_leaf = repo.rsplit('/').next().unwrap_or(repo);
        arr_from(Some(raw_val), "runs")
            .into_iter()
            .filter(|run| {
                let rr = s(run, "repo");
                rr.eq_ignore_ascii_case(repo)
                    || rr
                        .rsplit('/')
                        .next()
                        .is_some_and(|leaf| leaf.eq_ignore_ascii_case(repo_leaf))
            })
            .take(6)
            .map(|run| {
                let id = s(&run, "id");
                CastRunSummary {
                    url: format!("{base}/#run={id}"),
                    id,
                    status: s(&run, "status"),
                    commit: s(&run, "commit"),
                    ref_name: s(&run, "ref_name"),
                    started_at: s(&run, "started_at"),
                    duration_secs: run
                        .get("duration_secs")
                        .and_then(|n| n.as_u64())
                        .unwrap_or(0),
                }
            })
            .collect()
    }

    async fn fetch_bank_pins_for_repo(&self, repo: &str) -> Vec<BankPinSummary> {
        let base =
            env_str("VECO_BANK_URL").unwrap_or_else(|| "https://bank.bresilla.com".to_owned());
        let base = base.trim_end_matches('/');
        let cache_key = "veco:ext:bank_overview";
        let raw_val = if let Some(v) = self.cache.get_json::<serde_json::Value>(cache_key).await {
            v
        } else {
            let url = format!("{base}/bff/v1/bank/overview");
            let Ok(resp) = self
                .http
                .get(&url)
                .timeout(Duration::from_secs(3))
                .send()
                .await
            else {
                return Vec::new();
            };
            let Ok(v) = resp.json::<serde_json::Value>().await else {
                return Vec::new();
            };
            self.cache.put_json(cache_key, &v).await;
            v
        };
        let repo_leaf = repo.rsplit('/').next().unwrap_or(repo).to_ascii_lowercase();
        let prefix = format!("{repo_leaf}-");
        arr_from(Some(raw_val), "pins")
            .into_iter()
            .filter(|pin| {
                let name = s(pin, "name").to_ascii_lowercase();
                name == repo_leaf || name.starts_with(&prefix)
            })
            .take(8)
            .map(|pin| BankPinSummary {
                name: s(&pin, "name"),
                cache: s(&pin, "cache"),
                system: s(&pin, "system"),
                store_path: {
                    let sp = s(&pin, "store_path");
                    if sp.is_empty() { s(&pin, "path") } else { sp }
                },
            })
            .collect()
    }

    pub async fn badge_svg(&self, caller: &Identity, repo: &str, kind: &str) -> BffResult<Bytes> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let clean_kind = kind.trim().trim_start_matches('/');
        if !matches!(clean_kind, "ci.svg" | "release.svg" | "issues.svg") {
            return Err(BffError::bad_request("unsupported badge type"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/badge/{clean_kind}",
            encode_path_segments(repo)
        );
        self.call_bytes("GET", &path, caller, None, None).await
    }

    pub async fn tags(&self, caller: &Identity, repo: &str) -> BffResult<Vec<TagInfo>> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:tags:{actor}:{repo}");
        if let Some(cached) = self.cache.get_json::<Vec<TagInfo>>(&cache_key).await {
            return Ok(cached);
        }
        let path = format!("/api/v1/veco/repo/{}/-/tags", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        let out = parse_tags(val);
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn create_tag(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateTagReq,
    ) -> BffResult<ActionResult> {
        let name = req.name.trim();
        let target = req.target.trim();
        if name.is_empty() || target.is_empty() {
            return Err(BffError::bad_request("tag name and target are required"));
        }
        let path = format!("/api/v1/veco/repo/{}/-/tag", encode_path_segments(repo));
        let mut payload = serde_json::Map::new();
        payload.insert("name".to_owned(), serde_json::json!(name));
        payload.insert("target".to_owned(), serde_json::json!(target));
        if let Some(msg) = req
            .message
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            payload.insert("message".to_owned(), serde_json::json!(msg));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("tag {name} created"),
            redirect: None,
        })
    }

    pub async fn delete_tag(
        &self,
        caller: &Identity,
        repo: &str,
        tag: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/tag?rev={}",
            encode_path_segments(repo),
            encode_segment(tag)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("tag {tag} deleted"),
            redirect: None,
        })
    }

    pub async fn trigger_ci(
        &self,
        caller: &Identity,
        repo: &str,
        req: &TriggerCiReq,
    ) -> BffResult<ActionResult> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/ci/trigger",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        if let Some(r) = req
            .git_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("ref_name".to_owned(), serde_json::json!(r));
        }
        if let Some(c) = req
            .commit
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("commit".to_owned(), serde_json::json!(c));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "CI pipeline triggered".to_owned(),
            redirect: None,
        })
    }

    pub async fn ci_runs(
        &self,
        caller: &Identity,
        repo: &str,
        branch: Option<&str>,
        status: Option<&str>,
        limit: Option<u32>,
    ) -> BffResult<Vec<CastRunSummary>> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let mut params = Vec::new();
        if let Some(b) = branch.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(format!("branch={}", encode_segment(b)));
        }
        if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(format!("state={}", encode_segment(st)));
        }
        if let Some(lim) = limit {
            params.push(format!("limit={}", lim.clamp(1, 200)));
        }
        let qs = if params.is_empty() {
            String::new()
        } else {
            format!("?{}", params.join("&"))
        };
        let path = format!(
            "/api/v1/veco/repo/{}/-/ci/runs{qs}",
            encode_path_segments(repo)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "runs")
            .into_iter()
            .map(parse_cast_run)
            .collect())
    }

    pub async fn cancel_ci_run(
        &self,
        caller: &Identity,
        repo: &str,
        run_id: &str,
    ) -> BffResult<ActionResult> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let id = run_id.trim();
        if id.is_empty() {
            return Err(BffError::bad_request("CI run id is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/ci/runs/cancel",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": id });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("CI run {id} cancelled"),
            redirect: None,
        })
    }

    pub async fn compare(
        &self,
        caller: &Identity,
        repo: &str,
        base: &str,
        head: &str,
    ) -> BffResult<CompareResult> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/compare?base={}&head={}",
            encode_path_segments(repo),
            encode_segment(base),
            encode_segment(head)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_compare_result(base, head, val))
    }

    pub async fn diff(
        &self,
        caller: &Identity,
        repo: &str,
        base: &str,
        head: &str,
    ) -> BffResult<CompareResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/diff?base={}&head={}",
            encode_path_segments(repo),
            encode_segment(base),
            encode_segment(head)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_compare_result(base, head, val))
    }

    pub async fn interdiff(
        &self,
        caller: &Identity,
        repo: &str,
        from_base: &str,
        from_head: &str,
        to_base: &str,
        to_head: &str,
    ) -> BffResult<InterdiffResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/interdiff?from_base={}&from_head={}&to_base={}&to_head={}",
            encode_path_segments(repo),
            encode_segment(from_base),
            encode_segment(from_head),
            encode_segment(to_base),
            encode_segment(to_head),
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_interdiff_result(val))
    }

    pub async fn jj_evolog(
        &self,
        caller: &Identity,
        repo: &str,
        change_id: Option<&str>,
        rev: Option<&str>,
        limit: Option<usize>,
    ) -> BffResult<EvologReport> {
        require_repo_path(repo)?;
        let lim = limit.unwrap_or(50).clamp(1, 200);
        let mut path = format!(
            "/api/v1/veco/repo/{}/-/jj/evolog?limit={lim}",
            encode_path_segments(repo)
        );
        if let Some(cid) = change_id.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("&change_id=");
            path.push_str(&encode_segment(cid));
        } else if let Some(r) = rev.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("&rev=");
            path.push_str(&encode_segment(r));
        } else {
            return Err(BffError::bad_request("change_id or rev is required"));
        }
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_evolog_report(val))
    }

    pub async fn jj_conflicts(
        &self,
        caller: &Identity,
        repo: &str,
        rev: Option<&str>,
    ) -> BffResult<Vec<JjFileConflict>> {
        require_repo_path(repo)?;
        let r = rev
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("HEAD");
        let path = format!(
            "/api/v1/veco/repo/{}/-/jj/conflicts?rev={}",
            encode_path_segments(repo),
            encode_segment(r)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_jj_conflicts(Some(&val)))
    }

    pub async fn jj_ops(
        &self,
        caller: &Identity,
        repo: &str,
        limit: Option<usize>,
    ) -> BffResult<Vec<JjOpEntry>> {
        require_repo_path(repo)?;
        let lim = limit.unwrap_or(50).clamp(1, 200);
        let path = format!(
            "/api/v1/veco/repo/{}/-/jj/ops?limit={lim}",
            encode_path_segments(repo)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_jj_ops(val))
    }

    pub async fn jj_undo(
        &self,
        caller: &Identity,
        repo: &str,
        req: &JjUndoReq,
    ) -> BffResult<JjUndoReport> {
        require_repo_path(repo)?;
        let path = format!("/api/v1/veco/repo/{}/-/jj/undo", encode_path_segments(repo));
        let body = serde_json::json!({
            "op_id": req.op_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            "dry_run": req.dry_run,
        });
        let val = if req.dry_run {
            self.call_json_no_invalidate("POST", &path, caller, Some(&body))
                .await?
        } else {
            self.call_json("POST", &path, caller, Some(&body)).await?
        };
        Ok(parse_jj_undo_report(val))
    }

    pub async fn branches_info(&self, caller: &Identity, repo: &str) -> BffResult<Vec<BranchInfo>> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:branches:{actor}:{repo}");
        if let Some(cached) = self.cache.get_json::<Vec<BranchInfo>>(&cache_key).await {
            return Ok(cached);
        }
        let summary = self.repo_summary(caller, repo).await?;
        let def = if summary.default_branch.is_empty() {
            "main".to_owned()
        } else {
            summary.default_branch.clone()
        };
        let branches: Vec<String> = if summary.branches.is_empty() {
            vec![def.clone()]
        } else {
            summary.branches.clone()
        };
        let def_commits = self
            .commits(caller, repo, Some(&def))
            .await
            .unwrap_or_default();
        let def_set: HashSet<String> = def_commits.iter().map(|c| c.sha.clone()).collect();
        let def_last = def_commits.first().cloned();

        let mut out: Vec<BranchInfo> = Vec::with_capacity(branches.len());
        let mut others: Vec<String> = Vec::new();
        for b in branches {
            if b == def {
                out.push(BranchInfo {
                    name: b,
                    is_default: true,
                    ahead: 0,
                    behind: 0,
                    last_commit: def_last.clone(),
                });
            } else {
                others.push(b);
            }
        }
        let def_set_ref = &def_set;
        let def_commits_ref = &def_commits;
        let other_infos: Vec<BranchInfo> = stream::iter(others)
            .map(|b| async move {
                let cs = self
                    .commits(caller, repo, Some(&b))
                    .await
                    .unwrap_or_default();
                let b_set: HashSet<&str> = cs.iter().map(|c| c.sha.as_str()).collect();
                let ahead = cs.iter().filter(|c| !def_set_ref.contains(&c.sha)).count() as u32;
                let behind = def_commits_ref
                    .iter()
                    .filter(|c| !b_set.contains(c.sha.as_str()))
                    .count() as u32;
                BranchInfo {
                    name: b,
                    is_default: false,
                    ahead,
                    behind,
                    last_commit: cs.into_iter().next(),
                }
            })
            .buffer_unordered(12)
            .collect()
            .await;
        out.extend(other_infos);
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn commits(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<Vec<GitCommitItem>> {
        self.commits_filtered(caller, repo, git_ref, None, None, None)
            .await
    }

    pub async fn commits_filtered(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        file_path: Option<&str>,
        skip: Option<usize>,
        limit: Option<usize>,
    ) -> BffResult<Vec<GitCommitItem>> {
        let r = git_ref.unwrap_or("HEAD");
        let lim = limit.unwrap_or(50).clamp(1, 200);
        let fp_clean = file_path.map(str::trim).filter(|s| !s.is_empty());
        let sk_val = skip.unwrap_or(0);
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!(
            "veco:commits:{actor}:{repo}:{r}:{}:{sk_val}:{lim}",
            fp_clean.unwrap_or("")
        );
        if let Some(cached) = self.cache.get_json::<Vec<GitCommitItem>>(&cache_key).await {
            return Ok(cached);
        }
        let mut path = format!(
            "/api/v1/veco/repo/{}/-/commits?rev={}&limit={lim}",
            encode_path_segments(repo),
            encode_segment(r)
        );
        if let Some(fp) = fp_clean {
            path.push_str("&path=");
            path.push_str(&encode_segment(fp));
        }
        if sk_val > 0 {
            path.push_str(&format!("&skip={sk_val}"));
        }
        let val = self.call_json("GET", &path, caller, None).await?;
        let out: Vec<GitCommitItem> = arr_from(Some(val), "commits")
            .into_iter()
            .map(parse_commit)
            .collect();
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn commit_detail(
        &self,
        caller: &Identity,
        repo: &str,
        sha: &str,
    ) -> BffResult<GitCommitItem> {
        let enc = encode_path_segments(repo);
        let path = format!(
            "/api/v1/veco/repo/{enc}/-/commit?rev={}",
            encode_segment(sha)
        );
        let verify_path = format!(
            "/api/v1/veco/repo/{enc}/-/verify?rev={}",
            encode_segment(sha)
        );
        let (detail_res, verify_res) = tokio::join!(
            self.call_json("GET", &path, caller, None),
            self.call_json("GET", &verify_path, caller, None),
        );
        let val = detail_res?;
        let mut item = parse_commit_detail(val);
        if item.signature.is_none()
            && let Ok(v) = verify_res
            && let Some(sig) = parse_commit_signature(&v)
        {
            item.verified = sig.verified;
            item.signature = Some(sig);
        }
        Ok(item)
    }

    async fn commit_op(
        &self,
        caller: &Identity,
        repo: &str,
        op: &str,
        req: &CommitOpReq,
    ) -> BffResult<CommitOpResult> {
        require_repo_path(repo)?;
        let rev = req.rev.trim();
        let target_branch = req.target_branch.trim();
        if rev.is_empty() || target_branch.is_empty() {
            return Err(BffError::bad_request("rev and target_branch are required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/commit/{op}",
            encode_path_segments(repo)
        );
        let mut body = serde_json::json!({
            "rev": rev,
            "target_branch": target_branch,
        });
        if let Some(msg) = req
            .message
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert("message".to_owned(), serde_json::json!(msg));
        }
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(CommitOpResult {
            commit_oid: s_any(&val, &["commit_oid", "oid", "sha"]),
            branch: {
                let b = s_any(&val, &["branch", "target_branch"]);
                if b.is_empty() {
                    target_branch.to_owned()
                } else {
                    b
                }
            },
            change_id: {
                let cid = s(&val, "change_id");
                (!cid.is_empty()).then_some(cid)
            },
        })
    }

    pub async fn commit_cherry_pick(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CommitOpReq,
    ) -> BffResult<CommitOpResult> {
        self.commit_op(caller, repo, "cherry-pick", req).await
    }

    pub async fn commit_revert(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CommitOpReq,
    ) -> BffResult<CommitOpResult> {
        self.commit_op(caller, repo, "revert", req).await
    }

    pub async fn upload_attachment(
        &self,
        caller: &Identity,
        repo: &str,
        req: &UploadAttachmentReq,
    ) -> BffResult<AttachmentMeta> {
        const MAX_ATTACHMENT_BASE64_BYTES: usize = 14 * 1024 * 1024;
        require_repo_path(repo)?;
        let filename = req.filename.trim();
        if !validate_attachment_filename(filename) {
            return Err(BffError::bad_request("invalid attachment filename"));
        }
        let b64 = req.content_base64.trim();
        if b64.is_empty() {
            return Err(BffError::bad_request("attachment content is empty"));
        }
        if b64.len() > MAX_ATTACHMENT_BASE64_BYTES {
            return Err(BffError(UiError::new(
                StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
                "payload_too_large",
                "attachment exceeds maximum allowed size",
            )));
        }
        let safe_req_ct = sanitize_attachment_content_type(req.content_type.as_deref(), filename);
        let path = format!(
            "/api/v1/veco/repo/{}/-/attachments",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "filename": filename,
            "content_base64": b64,
            "content_type": safe_req_ct,
        });
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        let id = s(&val, "id");
        let ret_filename = {
            let f = s(&val, "filename");
            if f.is_empty() { filename.to_owned() } else { f }
        };
        if !validate_attachment_id(&id) || !validate_attachment_filename(&ret_filename) {
            return Err(BffError::upstream(
                "upstream returned invalid attachment identifier",
            ));
        }
        let canonical = repo.trim().trim_matches('/');
        let bff_url = format!(
            "/bff/v1/veco/repo/{}/attachments/{}/{}",
            encode_repo_id(canonical),
            encode_segment(&id),
            encode_segment(&ret_filename),
        );
        let upstream_ct = s(&val, "content_type");
        let safe_ret_ct = sanitize_attachment_content_type(
            (!upstream_ct.is_empty()).then_some(upstream_ct.as_str()),
            &ret_filename,
        );
        Ok(AttachmentMeta {
            id,
            filename: ret_filename,
            content_type: safe_ret_ct,
            size: val.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
            sha256: s(&val, "sha256"),
            url: bff_url,
        })
    }

    pub async fn get_attachment(
        &self,
        caller: &Identity,
        repo: &str,
        att_id: &str,
        filename: &str,
    ) -> BffResult<UpstreamAttachmentResponse> {
        require_repo_path(repo)?;
        if !validate_attachment_id(att_id) || !validate_attachment_filename(filename) {
            return Err(BffError::bad_request("invalid attachment path"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/attachments/{}/{}",
            encode_path_segments(repo),
            encode_segment(att_id),
            encode_segment(filename),
        );
        self.call_attachment_bytes(&path, caller).await
    }

    pub async fn blame(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
        file_path: &str,
    ) -> BffResult<Vec<BlameLine>> {
        let r = git_ref.unwrap_or("HEAD");
        let path = format!(
            "/api/v1/veco/repo/{}/-/blame?rev={}&path={}",
            encode_path_segments(repo),
            encode_segment(r),
            encode_segment(file_path)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_blame_lines(val))
    }

    pub async fn issues(&self, caller: &Identity, repo: &str) -> BffResult<Vec<GitIssue>> {
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:issues:{actor}:{repo}");
        if let Some(cached) = self.cache.get_json::<Vec<GitIssue>>(&cache_key).await {
            return Ok(cached);
        }
        let path = format!("/api/v1/veco/repo/{}/-/issues", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        let out: Vec<GitIssue> = arr_from(Some(val), "issues")
            .into_iter()
            .map(|i| parse_issue_item(&i))
            .collect();
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn create_issue(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateIssueReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!("/api/v1/veco/repo/{}/-/issues", encode_path_segments(repo));
        let body = serde_json::json!({
            "title": req.title,
            "body": req.body,
            "labels": req.labels,
            "assignees": [],
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "issue opened".to_owned(),
            redirect: None,
        })
    }

    pub async fn comment_issue(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CommentIssueReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/comment",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "body": req.body });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "comment added".to_owned(),
            redirect: None,
        })
    }

    pub async fn set_issue_state(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetStateReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/state",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        payload.insert("id".to_owned(), serde_json::json!(req.id));
        payload.insert("state".to_owned(), serde_json::json!(req.state));
        if let Some(reason) = req
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("reason".to_owned(), serde_json::json!(reason));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("issue {}", req.state),
            redirect: None,
        })
    }

    pub async fn update_issue_meta(
        &self,
        caller: &Identity,
        repo: &str,
        req: &UpdateIssueMetaReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let enc = encode_path_segments(repo);
        if req.title.is_some() || req.body.is_some() {
            let path = format!("/api/v1/veco/repo/{enc}/-/issues/edit");
            let mut payload = serde_json::Map::new();
            payload.insert("id".to_owned(), serde_json::json!(req.id));
            if let Some(title) = &req.title {
                payload.insert("title".to_owned(), serde_json::json!(title));
            }
            if let Some(body) = &req.body {
                payload.insert("body".to_owned(), serde_json::json!(body));
            }
            let body = serde_json::Value::Object(payload);
            let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        }
        if !req.add_labels.is_empty() || !req.remove_labels.is_empty() {
            let path = format!("/api/v1/veco/repo/{enc}/-/issues/label");
            let body = serde_json::json!({
                "id": req.id,
                "add": req.add_labels,
                "remove": req.remove_labels,
            });
            let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        }
        if !req.add_assignees.is_empty() || !req.remove_assignees.is_empty() {
            let path = format!("/api/v1/veco/repo/{enc}/-/issues/assign");
            let body = serde_json::json!({
                "id": req.id,
                "add": req.add_assignees,
                "remove": req.remove_assignees,
            });
            let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        }
        Ok(ActionResult {
            ok: true,
            message: "issue updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn edit_issue(
        &self,
        caller: &Identity,
        repo: &str,
        req: &EditIssueReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/edit",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        payload.insert("id".to_owned(), serde_json::json!(req.id));
        if let Some(title) = &req.title {
            payload.insert("title".to_owned(), serde_json::json!(title));
        }
        if let Some(body) = &req.body {
            payload.insert("body".to_owned(), serde_json::json!(body));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "issue updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn set_issue_milestone(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetMilestoneReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/milestone",
            encode_path_segments(repo)
        );
        let milestone = req
            .milestone
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let body = serde_json::json!({ "id": req.id, "milestone": milestone });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: match milestone {
                Some(m) => format!("milestone set to {m}"),
                None => "milestone cleared".to_owned(),
            },
            redirect: None,
        })
    }

    pub async fn set_issue_pin(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetPinReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/pin",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "pinned": req.pinned });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if req.pinned {
                "issue pinned".to_owned()
            } else {
                "issue unpinned".to_owned()
            },
            redirect: None,
        })
    }

    pub async fn set_issue_lock(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetLockReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/lock",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "locked": req.locked });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if req.locked {
                "issue locked".to_owned()
            } else {
                "issue unlocked".to_owned()
            },
            redirect: None,
        })
    }

    pub async fn edit_issue_comment(
        &self,
        caller: &Identity,
        repo: &str,
        req: &EditCommentReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/comment/edit",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "id": req.id,
            "comment_id": req.comment_id,
            "body": req.body,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if req.body.is_some() {
                "comment updated".to_owned()
            } else {
                "comment deleted".to_owned()
            },
            redirect: None,
        })
    }

    pub async fn delete_issue(
        &self,
        caller: &Identity,
        repo: &str,
        id: &str,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/delete",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": id });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "issue deleted".to_owned(),
            redirect: None,
        })
    }

    pub async fn transfer_issue(
        &self,
        caller: &Identity,
        repo: &str,
        req: &TransferIssueReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let dst = req.dst.trim();
        if !validate_namespace_path(dst) {
            return Err(BffError::bad_request("invalid destination repository path"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/transfer",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "dst": dst });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("issue transferred to {dst}"),
            redirect: None,
        })
    }

    pub async fn patches(&self, caller: &Identity, repo: &str) -> BffResult<Vec<GitPatch>> {
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:patches:{actor}:{repo}");
        if let Some(cached) = self.cache.get_json::<Vec<GitPatch>>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let path = format!("/api/v1/veco/repo/{enc}/-/patches");
        let val = self.call_json("GET", &path, caller, None).await?;
        let raw_patches = arr_from(Some(val), "patches");
        if raw_patches.is_empty() {
            let empty: Vec<GitPatch> = Vec::new();
            self.cache.put_json(cache_key, &empty).await;
            return Ok(empty);
        }
        let sum_path = format!("/api/v1/veco/repo/{enc}/-/summary");
        let repo_checks = self
            .call_json("GET", &sum_path, caller, None)
            .await
            .ok()
            .map(|sv| parse_ci_statuses(&sv))
            .unwrap_or_default();
        let out: Vec<GitPatch> = raw_patches
            .into_iter()
            .map(|p| parse_patch_item(&p, &repo_checks))
            .collect();
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn create_patch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreatePatchReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!("/api/v1/veco/repo/{}/-/patches", encode_path_segments(repo));
        let mut body = serde_json::json!({
            "title": req.title,
            "body": req.body,
            "description": req.body,
            "head": req.head_branch,
            "head_branch": req.head_branch,
            "base": req.base_branch,
            "base_branch": req.base_branch,
            "labels": req.labels,
            "draft": req.draft,
        });
        if let Some(hr) = req
            .head_repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            require_repo_path(hr)?;
            body["head_repo"] = serde_json::Value::String(hr.to_owned());
        }
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "patch opened".to_owned(),
            redirect: None,
        })
    }

    pub async fn repo_forks(
        &self,
        caller: &Identity,
        repo: &str,
    ) -> BffResult<Vec<GitRepoSummary>> {
        require_repo_path(repo)?;
        let path = format!("/api/v1/veco/repo/{}/-/forks", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        let raw = if val.is_array() {
            val.as_array().cloned().unwrap_or_default()
        } else {
            let from_forks = arr_from(Some(val.clone()), "forks");
            if !from_forks.is_empty() {
                from_forks
            } else {
                arr_from(Some(val), "repos")
            }
        };
        Ok(raw
            .into_iter()
            .map(|r| parse_repo_summary(r, caller.user.as_deref()))
            .collect())
    }

    pub async fn repo_templates(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<RepoTemplates> {
        require_repo_path(repo)?;
        let mut path = format!(
            "/api/v1/veco/repo/{}/-/templates",
            encode_path_segments(repo)
        );
        if let Some(r) = git_ref.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("?rev=");
            path.push_str(&encode_segment(r));
        }
        let val = self.call_json("GET", &path, caller, None).await?;
        let parse_list = |key: &str| -> Vec<RepoTemplate> {
            val.get(key)
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|t| RepoTemplate {
                            name: s(t, "name"),
                            about: s(t, "about"),
                            title: s(t, "title"),
                            labels: s_arr(t.get("labels")),
                            body: s(t, "body"),
                            path: s(t, "path"),
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(RepoTemplates {
            issue_templates: parse_list("issue_templates"),
            patch_templates: parse_list("patch_templates"),
        })
    }

    pub async fn lfs_locks(&self, caller: &Identity, repo: &str) -> BffResult<Vec<LfsLockInfo>> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/lfs/locks",
            encode_path_segments(repo)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_lfs_locks(val))
    }

    pub async fn lfs_download(
        &self,
        caller: &Identity,
        repo: &str,
        oid: &str,
        size: u64,
    ) -> BffResult<UpstreamAssetResponse> {
        require_repo_path(repo)?;
        let oid = oid.trim().to_ascii_lowercase();
        if oid.len() != 64 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BffError::bad_request("invalid Git LFS SHA-256 OID"));
        }
        let batch_body = serde_json::to_vec(&serde_json::json!({
            "operation": "download",
            "transfers": ["basic"],
            "objects": [{ "oid": oid, "size": size }],
        }))
        .map_err(|e| BffError::internal(format!("failed to encode LFS batch request: {e}")))?;

        let batch_path = format!("/{}.git/info/lfs/objects/batch", encode_path_segments(repo));
        let batch_val = self.post_lfs_batch(&batch_path, caller, batch_body).await?;

        let obj = batch_val
            .get("objects")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .ok_or_else(|| BffError::not_found("LFS object not found in batch response"))?;
        if let Some(err) = obj.get("error") {
            let code = err.get("code").and_then(|c| c.as_u64()).unwrap_or(404) as u16;
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("LFS object download failed");
            return Err(BffError::from_upstream_response(
                StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_GATEWAY),
                msg,
            ));
        }
        let dl = obj
            .get("actions")
            .and_then(|a| a.get("download"))
            .ok_or_else(|| BffError::not_found("LFS object has no download action"))?;
        let href = dl
            .get("href")
            .and_then(|h| h.as_str())
            .filter(|h| h.starts_with("http://") || h.starts_with("https://"))
            .ok_or_else(|| BffError::upstream("invalid LFS download URL"))?;
        let extra_headers: Vec<(String, String)> = dl
            .get("header")
            .and_then(|h| h.as_object())
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect()
            })
            .unwrap_or_default();

        if extra_headers.is_empty() {
            return Ok(UpstreamAssetResponse::Redirect(href.to_owned()));
        }

        let mut req = self.http.get(href);
        for (k, v) in &extra_headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let res = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("LFS object fetch failed: {e}")))?;
        let st = res.status();
        let ct = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = res
            .bytes()
            .await
            .map_err(|e| BffError::upstream(format!("LFS object read failed: {e}")))?;
        if !st.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            return Err(BffError::from_upstream_response(st, &text));
        }
        Ok(UpstreamAssetResponse::Bytes {
            bytes,
            content_type: ct,
        })
    }

    async fn post_lfs_batch(
        &self,
        batch_path: &str,
        caller: &Identity,
        body: Vec<u8>,
    ) -> BffResult<serde_json::Value> {
        const LFS_MIME: &str = "application/vnd.git-lfs+json";
        let hdrs = self.build_headers(caller, Some(LFS_MIME)).await;
        let not_configured_msg = "Git LFS backend is not configured for this repository; use 'View raw pointer' to inspect the pointer file";

        let raw_bytes = if let Some(base) = &self.http_url {
            let url = format!("{}{}", base.trim_end_matches('/'), batch_path);
            let mut req = self
                .http
                .post(&url)
                .header(reqwest::header::ACCEPT, LFS_MIME);
            for (k, v) in &hdrs {
                if !k.eq_ignore_ascii_case("accept") {
                    req = req.header(k.as_str(), v.as_str());
                }
            }
            let res = req
                .body(body)
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("LFS batch request failed: {e}")))?;
            let st = res.status();
            let bytes = res
                .bytes()
                .await
                .map_err(|e| BffError::upstream(format!("LFS batch read failed: {e}")))?;
            if st == StatusCode::NOT_FOUND {
                return Err(BffError::not_found(not_configured_msg));
            }
            if !st.is_success() {
                let text = String::from_utf8_lossy(&bytes);
                return Err(BffError::from_upstream_response(st, &text));
            }
            bytes
        } else {
            let sock = self
                .socket_path
                .as_ref()
                .ok_or_else(|| BffError::internal("VECO_SOCKET or VECO_URL must be configured"))?;
            let stream = UnixStream::connect(sock).await.map_err(|e| {
                BffError::upstream(format!("failed to connect to {}: {e}", sock.display()))
            })?;
            let io = TokioIo::new(stream);
            let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
                .await
                .map_err(|e| BffError::upstream(format!("veco UDS handshake failed: {e}")))?;
            tokio::spawn(async move {
                let _ = conn.await;
            });

            let mut builder = Request::builder()
                .method("POST")
                .uri(batch_path)
                .header(header::HOST, "veco.local")
                .header(header::ACCEPT, LFS_MIME)
                .header(header::CONTENT_LENGTH, body.len());
            for (k, v) in &hdrs {
                if !k.eq_ignore_ascii_case("accept") {
                    builder = builder.header(k.as_str(), v.as_str());
                }
            }
            let req = builder
                .body(Full::new(Bytes::from(body.clone())))
                .map_err(|e| BffError::internal(format!("failed to build LFS UDS request: {e}")))?;
            let resp = sender
                .send_request(req)
                .await
                .map_err(|e| BffError::upstream(format!("veco UDS LFS request failed: {e}")))?;
            let status = resp.status();
            if status.is_redirection()
                && let Some(loc) = resp
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            {
                let res = self
                    .http
                    .post(loc)
                    .header(reqwest::header::CONTENT_TYPE, LFS_MIME)
                    .header(reqwest::header::ACCEPT, LFS_MIME)
                    .body(body)
                    .send()
                    .await
                    .map_err(|e| {
                        BffError::upstream(format!("LFS redirect batch request failed: {e}"))
                    })?;
                let st = res.status();
                let bytes = res
                    .bytes()
                    .await
                    .map_err(|e| BffError::upstream(format!("LFS batch read failed: {e}")))?;
                if st == StatusCode::NOT_FOUND {
                    return Err(BffError::not_found(not_configured_msg));
                }
                if !st.is_success() {
                    let text = String::from_utf8_lossy(&bytes);
                    return Err(BffError::from_upstream_response(st, &text));
                }
                bytes
            } else {
                let bytes = resp
                    .into_body()
                    .collect()
                    .await
                    .map_err(|e| BffError::upstream(format!("veco UDS LFS read failed: {e}")))?
                    .to_bytes();
                let st = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
                if st == StatusCode::NOT_FOUND {
                    return Err(BffError::not_found(not_configured_msg));
                }
                if !st.is_success() {
                    let text = String::from_utf8_lossy(&bytes);
                    return Err(BffError::from_upstream_response(st, &text));
                }
                bytes
            }
        };

        serde_json::from_slice(&raw_bytes)
            .map_err(|e| BffError::upstream(format!("invalid LFS batch JSON response: {e}")))
    }

    pub async fn react_issue(
        &self,
        caller: &Identity,
        repo: &str,
        issue_id: &str,
        req: &ReactReq,
    ) -> BffResult<GitIssue> {
        require_repo_path(repo)?;
        let emoji = req.emoji.trim();
        if emoji.is_empty() {
            return Err(BffError::bad_request("reaction emoji is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/react",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "id": issue_id,
            "comment_id": req.comment_id,
            "emoji": emoji,
            "add": req.add,
        });
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(parse_issue_item(&val))
    }

    pub async fn react_patch(
        &self,
        caller: &Identity,
        repo: &str,
        patch_id: &str,
        req: &ReactReq,
    ) -> BffResult<GitPatch> {
        require_repo_path(repo)?;
        let emoji = req.emoji.trim();
        if emoji.is_empty() {
            return Err(BffError::bad_request("reaction emoji is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/react",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "id": patch_id,
            "comment_id": req.comment_id,
            "emoji": emoji,
            "add": req.add,
        });
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(parse_patch_item(&val, &[]))
    }

    pub async fn patch_readiness(
        &self,
        caller: &Identity,
        repo: &str,
        id: &str,
    ) -> BffResult<PatchReadiness> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/readiness?id={}",
            encode_path_segments(repo),
            encode_segment(id)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        let items = val
            .get("items")
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|it| PatchReadinessItem {
                        key: s(it, "key"),
                        detail: s(it, "detail"),
                        required: it.get("required").and_then(|b| b.as_bool()).unwrap_or(true),
                        passed: it.get("passed").and_then(|b| b.as_bool()).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(PatchReadiness {
            ready: val.get("ready").and_then(|b| b.as_bool()).unwrap_or(false),
            items,
            require_codeowners: val
                .get("require_codeowners")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            codeowners_satisfied: val
                .get("codeowners_satisfied")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            matched_codeowners: s_arr(val.get("matched_codeowners")),
            missing_codeowners: s_arr(val.get("missing_codeowners")),
        })
    }

    pub async fn patch_suggested_reviewers(
        &self,
        caller: &Identity,
        repo: &str,
        id: &str,
    ) -> BffResult<Vec<ReviewerSuggestion>> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/reviewers/suggest?id={}",
            encode_path_segments(repo),
            encode_segment(id)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        let rows = arr_from(Some(val), "reviewers");
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let username = s(&r, "username");
                if username.is_empty() {
                    return None;
                }
                Some(ReviewerSuggestion {
                    username,
                    commit_count: r.get("commit_count").and_then(|n| n.as_u64()).unwrap_or(0),
                    score: r.get("score").and_then(|n| n.as_u64()).unwrap_or(0),
                    is_codeowner: r
                        .get("is_codeowner")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false),
                    reason: s(&r, "reason"),
                })
            })
            .collect())
    }

    pub async fn patch_mergeable(
        &self,
        caller: &Identity,
        repo: &str,
        id: &str,
    ) -> BffResult<PatchMergeability> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/mergeable?id={}",
            encode_path_segments(repo),
            encode_segment(id)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_patch_mergeability(val))
    }

    pub async fn patch_diff(
        &self,
        caller: &Identity,
        repo: &str,
        id: &str,
    ) -> BffResult<CompareResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/diff?id={}",
            encode_path_segments(repo),
            encode_segment(id)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_compare_result("", "", val))
    }

    pub async fn patch_interdiff(
        &self,
        caller: &Identity,
        repo: &str,
        id: &str,
        from_rev: Option<&str>,
        to_rev: Option<&str>,
    ) -> BffResult<InterdiffResult> {
        require_repo_path(repo)?;
        let mut path = format!(
            "/api/v1/veco/repo/{}/-/patches/interdiff?id={}",
            encode_path_segments(repo),
            encode_segment(id)
        );
        if let Some(f) = from_rev.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("&from_rev=");
            path.push_str(&encode_segment(f));
        }
        if let Some(t) = to_rev.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("&to_rev=");
            path.push_str(&encode_segment(t));
        }
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_interdiff_result(val))
    }

    pub async fn patch_stack_sync(
        &self,
        caller: &Identity,
        repo: &str,
        req: &StackSyncReq,
    ) -> BffResult<serde_json::Value> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/stack/sync",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        if let Some(base) = req
            .base_branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("base_branch".to_owned(), serde_json::json!(base));
        }
        if let Some(draft) = req.draft {
            payload.insert("draft".to_owned(), serde_json::json!(draft));
        }
        let body = serde_json::Value::Object(payload);
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(val)
    }

    pub async fn patch_stack_restack(
        &self,
        caller: &Identity,
        repo: &str,
        req: &StackRestackReq,
    ) -> BffResult<StackRestackReport> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/stack/restack",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        if let Some(sid) = req
            .stack_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("stack_id".to_owned(), serde_json::json!(sid));
        }
        if let Some(pid) = req
            .patch_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("patch_id".to_owned(), serde_json::json!(pid));
        }
        let body = serde_json::Value::Object(payload);
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(parse_stack_restack_report(val))
    }

    pub async fn patch_stack_merge(
        &self,
        caller: &Identity,
        repo: &str,
        req: &StackMergeReq,
    ) -> BffResult<StackMergeReport> {
        require_repo_path(repo)?;
        let stack_id = req
            .stack_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let patch_id = req
            .patch_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if stack_id.is_none() && patch_id.is_none() {
            return Err(BffError::bad_request("stack_id or patch_id is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/stack/merge",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        if let Some(sid) = stack_id {
            payload.insert("stack_id".to_owned(), serde_json::json!(sid));
        }
        if let Some(pid) = patch_id {
            payload.insert("patch_id".to_owned(), serde_json::json!(pid));
        }
        if let Some(st) = req
            .strategy
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("strategy".to_owned(), serde_json::json!(st));
        }
        if let Some(del) = req.delete_branches {
            payload.insert("delete_branches".to_owned(), serde_json::json!(del));
        }
        let body = serde_json::Value::Object(payload);
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(parse_stack_merge_report(val))
    }

    pub async fn update_patch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &UpdatePatchReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/update",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        payload.insert("id".to_owned(), serde_json::json!(req.id));
        if let Some(head) = req.head.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("head".to_owned(), serde_json::json!(head));
        }
        if let Some(desc) = req
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("description".to_owned(), serde_json::json!(desc));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "patch revision updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn edit_patch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &EditPatchReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/edit",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        payload.insert("id".to_owned(), serde_json::json!(req.id));
        if let Some(title) = &req.title {
            payload.insert("title".to_owned(), serde_json::json!(title));
        }
        if let Some(body) = &req.body {
            payload.insert("body".to_owned(), serde_json::json!(body));
        }
        if let Some(base) = req.base.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("base".to_owned(), serde_json::json!(base));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "patch updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn label_patch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &LabelItemReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/label",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "id": req.id,
            "add": req.add,
            "remove": req.remove,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "patch labels updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn set_patch_milestone(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetMilestoneReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/milestone",
            encode_path_segments(repo)
        );
        let milestone = req
            .milestone
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let body = serde_json::json!({ "id": req.id, "milestone": milestone });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: match milestone {
                Some(m) => format!("milestone set to {m}"),
                None => "milestone cleared".to_owned(),
            },
            redirect: None,
        })
    }

    pub async fn set_patch_lock(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetLockReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/lock",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "locked": req.locked });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if req.locked {
                "patch locked".to_owned()
            } else {
                "patch unlocked".to_owned()
            },
            redirect: None,
        })
    }

    pub async fn edit_patch_comment(
        &self,
        caller: &Identity,
        repo: &str,
        req: &EditCommentReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/comment/edit",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "id": req.id,
            "comment_id": req.comment_id,
            "body": req.body,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if req.body.is_some() {
                "comment updated".to_owned()
            } else {
                "comment deleted".to_owned()
            },
            redirect: None,
        })
    }

    pub async fn update_patch_branch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &UpdatePatchBranchReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/update-branch",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "rebase": req.rebase });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: if req.rebase {
                "patch branch rebased onto base".to_owned()
            } else {
                "patch branch merged with base".to_owned()
            },
            redirect: None,
        })
    }

    pub async fn review_patch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &ReviewPatchReq,
    ) -> BffResult<ActionResult> {
        let enc = encode_path_segments(repo);
        let has_inline = req.path.as_deref().is_some_and(|fp| !fp.trim().is_empty())
            || req
                .reply_to
                .as_deref()
                .is_some_and(|rt| !rt.trim().is_empty());
        if has_inline {
            let path = format!("/api/v1/veco/repo/{enc}/-/patches/comment");
            let mut payload = serde_json::Map::new();
            payload.insert("id".to_owned(), serde_json::json!(req.id));
            payload.insert("body".to_owned(), serde_json::json!(req.body));
            if let Some(fp) = req.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                payload.insert("file_path".to_owned(), serde_json::json!(fp));
                payload.insert("line".to_owned(), serde_json::json!(req.line.unwrap_or(1)));
            }
            if let Some(side) = req.side.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                payload.insert("side".to_owned(), serde_json::json!(side));
            }
            if let Some(rt) = req
                .reply_to
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                payload.insert("reply_to".to_owned(), serde_json::json!(rt));
            }
            let body = serde_json::Value::Object(payload);
            let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        } else {
            let verdict = match req.verdict.as_str() {
                "approved" | "accept" => "accept",
                "changes_requested" | "reject" => "reject",
                _ => "comment",
            };
            let path = format!("/api/v1/veco/repo/{enc}/-/patches/review");
            let body = serde_json::json!({
                "id": req.id,
                "verdict": verdict,
                "summary": req.body,
            });
            let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        }
        Ok(ActionResult {
            ok: true,
            message: "review submitted".to_owned(),
            redirect: None,
        })
    }

    pub async fn merge_patch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &MergePatchReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/merge",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "id": req.id,
            "strategy": req.strategy,
            "delete_branch": req.delete_branch,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: "patch merged".to_owned(),
            redirect: None,
        })
    }

    pub async fn revert_patch(
        &self,
        caller: &Identity,
        repo: &str,
        patch_id: &str,
        req: &RevertPatchReq,
    ) -> BffResult<GitPatch> {
        require_repo_path(repo)?;
        let pid = patch_id.trim();
        if pid.is_empty() {
            return Err(BffError::bad_request("patch id is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/revert",
            encode_path_segments(repo)
        );
        let mut body = serde_json::json!({ "id": pid });
        if let Some(title) = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert("title".to_owned(), serde_json::json!(title));
        }
        if let Some(draft) = req.draft
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert("draft".to_owned(), serde_json::json!(draft));
        }
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        let patch_val = val.get("patch").unwrap_or(&val);
        Ok(parse_patch_item(patch_val, &[]))
    }

    pub async fn set_patch_state(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetStateReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let upstream_state = match req.state.as_str() {
            "closed" | "archived" => "archived",
            "draft" => "draft",
            _ => "open",
        };
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/state",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "state": upstream_state });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("patch {}", req.state),
            redirect: None,
        })
    }

    pub async fn releases(&self, caller: &Identity, repo: &str) -> BffResult<Vec<GitRelease>> {
        require_repo_path(repo)?;
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:releases:{actor}:{repo}");
        if let Some(cached) = self.cache.get_json::<Vec<GitRelease>>(&cache_key).await {
            return Ok(cached);
        }
        let enc = encode_path_segments(repo);
        let path = format!("/api/v1/veco/repo/{enc}/-/releases");
        let links_path = format!("/api/v1/veco/repo/{enc}/-/releases/links");
        let (val_res, links_res) = tokio::join!(
            self.call_json("GET", &path, caller, None),
            self.call_json("GET", &links_path, caller, None),
        );
        let val = val_res?;
        let all_links: Vec<ReleaseLink> = arr_from(links_res.ok(), "links")
            .into_iter()
            .map(|l| rewrite_release_link(repo, "", parse_release_link(l)))
            .collect();
        let out: Vec<GitRelease> = arr_from(Some(val), "releases")
            .into_iter()
            .map(|r| {
                let body = s(&r, "body");
                let tag = {
                    let t = s(&r, "tag_name");
                    if t.is_empty() { s(&r, "tag") } else { t }
                };
                let id = {
                    let raw = s(&r, "id");
                    if raw.is_empty() { tag.clone() } else { raw }
                };
                let prerelease = r
                    .get("prerelease")
                    .and_then(|b| b.as_bool())
                    .unwrap_or_else(|| tag.contains('-'));
                let mut links: Vec<ReleaseLink> = r
                    .get("links")
                    .and_then(|a| a.as_array())
                    .map(|arr| {
                        arr.iter()
                            .cloned()
                            .map(|l| rewrite_release_link(repo, &tag, parse_release_link(l)))
                            .collect()
                    })
                    .unwrap_or_default();
                for ext in &all_links {
                    if ext.tag == tag && !links.iter().any(|l| l.name == ext.name) {
                        links.push(rewrite_release_link(repo, &tag, ext.clone()));
                    }
                }
                GitRelease {
                    id,
                    tag_name: tag.clone(),
                    title: {
                        let t = s(&r, "title");
                        if t.is_empty() { tag.clone() } else { t }
                    },
                    body_html: Some(render_markdown_safe(&body)),
                    body,
                    draft: r.get("draft").and_then(|b| b.as_bool()).unwrap_or(false),
                    prerelease,
                    author: s(&r, "author"),
                    published_at: ts_field(&r, &["published_at", "created_at", "timestamp"]),
                    assets: r
                        .get("assets")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .enumerate()
                                .map(|(idx, a)| {
                                    let name = s(a, "name");
                                    let aid = {
                                        let raw = s(a, "id");
                                        if raw.is_empty() {
                                            format!("{tag}-{idx}")
                                        } else {
                                            raw
                                        }
                                    };
                                    ReleaseAsset {
                                        id: aid,
                                        download_url: format!(
                                            "/bff/v1/veco/repo/{}/releases/{}/assets/{}",
                                            encode_repo_id(repo),
                                            encode_segment(&tag),
                                            encode_segment(&name)
                                        ),
                                        name,
                                        size_bytes: a
                                            .get("size_bytes")
                                            .or_else(|| a.get("size"))
                                            .and_then(|n| n.as_u64())
                                            .unwrap_or(0),
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    links,
                }
            })
            .collect();
        self.cache.put_json(cache_key, &out).await;
        Ok(out)
    }

    pub async fn release_links(
        &self,
        caller: &Identity,
        repo: &str,
    ) -> BffResult<Vec<ReleaseLink>> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/releases/links",
            encode_path_segments(repo)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "links")
            .into_iter()
            .map(|l| rewrite_release_link(repo, "", parse_release_link(l)))
            .collect())
    }

    pub async fn create_release_link(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateReleaseLinkReq,
    ) -> BffResult<ActionResult> {
        let tag = req.tag.trim();
        let name = req.name.trim();
        let url = req.url.trim();
        if tag.is_empty() || name.is_empty() || url.is_empty() {
            return Err(BffError::bad_request("tag, name, and url are required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/releases/links",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        payload.insert("tag".to_owned(), serde_json::json!(tag));
        payload.insert("name".to_owned(), serde_json::json!(name));
        payload.insert("url".to_owned(), serde_json::json!(url));
        if let Some(sha) = req
            .sha256
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("sha256".to_owned(), serde_json::json!(sha));
        }
        if let Some(sz) = req.size {
            payload.insert("size".to_owned(), serde_json::json!(sz));
        }
        if let Some(ct) = req
            .content_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("content_type".to_owned(), serde_json::json!(ct));
        }
        if let Some(plat) = req
            .platform
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("platform".to_owned(), serde_json::json!(plat));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("attached external asset '{name}' to {tag}"),
            redirect: None,
        })
    }

    pub async fn delete_release_link(
        &self,
        caller: &Identity,
        repo: &str,
        tag: &str,
        name: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/releases/links?tag={}&name={}",
            encode_path_segments(repo),
            encode_segment(tag),
            encode_segment(name)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("removed external asset '{name}'"),
            redirect: None,
        })
    }

    pub async fn create_release(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateReleaseReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!("/api/v1/veco/repo/{}/-/release", encode_path_segments(repo));
        let body = serde_json::json!({
            "tag": req.tag_name,
            "title": req.title,
            "body": req.body,
            "draft": req.draft,
            "prerelease": req.prerelease,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("release {} published", req.tag_name),
            redirect: None,
        })
    }

    pub async fn edit_release(
        &self,
        caller: &Identity,
        repo: &str,
        req: &EditReleaseReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let tag = req.tag_name.trim();
        let title = req.title.trim();
        if tag.is_empty() || title.is_empty() {
            return Err(BffError::bad_request("tag and title are required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/release/edit",
            encode_path_segments(repo)
        );
        let mut payload = serde_json::Map::new();
        payload.insert("tag".to_owned(), serde_json::json!(tag));
        payload.insert("title".to_owned(), serde_json::json!(title));
        payload.insert("body".to_owned(), serde_json::json!(req.body));
        if let Some(draft) = req.draft {
            payload.insert("draft".to_owned(), serde_json::json!(draft));
        }
        if let Some(pre) = req.prerelease {
            payload.insert("prerelease".to_owned(), serde_json::json!(pre));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("release {tag} updated"),
            redirect: None,
        })
    }

    pub async fn delete_release(
        &self,
        caller: &Identity,
        repo: &str,
        tag: &str,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/release?rev={}",
            encode_path_segments(repo),
            encode_segment(tag)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("release {tag} deleted"),
            redirect: None,
        })
    }

    pub async fn upload_release_asset(
        &self,
        caller: &Identity,
        repo: &str,
        tag: &str,
        filename: &str,
        bytes: Bytes,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/repos/{}/releases/{}/assets",
            encode_path_segments(repo),
            encode_segment(tag),
        );
        let boundary = make_multipart_boundary(&bytes);
        let safe_name = filename.replace(['"', '\r', '\n'], "_");
        let mut body = Vec::with_capacity(bytes.len() + 256);
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"file\"; filename=\"{safe_name}\"\r\n\
                 Content-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let ct = format!("multipart/form-data; boundary={boundary}");
        let _ = self
            .call("POST", &path, caller, Some(Bytes::from(body)), Some(&ct))
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("uploaded asset '{filename}' to {tag}"),
            redirect: None,
        })
    }

    pub async fn download_release_asset(
        &self,
        caller: &Identity,
        repo: &str,
        tag: &str,
        filename: &str,
    ) -> BffResult<UpstreamAssetResponse> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let path = format!(
            "/api/v1/repos/{}/releases/{}/assets/{}",
            encode_path_segments(repo),
            encode_segment(tag),
            encode_segment(filename)
        );
        self.call_bytes_or_redirect("GET", &path, caller).await
    }

    pub async fn wiki(&self, caller: &Identity, repo: &str) -> BffResult<Vec<WikiPage>> {
        let enc = encode_path_segments(repo);
        let path = format!("/api/v1/veco/repo/{enc}/-/wiki");
        let val = self.call_json("GET", &path, caller, None).await?;
        let entries = arr_from(Some(val), "pages");
        let mut pages = Vec::with_capacity(entries.len());
        for w in entries {
            let slug = s(&w, "slug");
            if slug.is_empty() {
                continue;
            }
            let mut content = s(&w, "content");
            if content.is_empty() {
                let page_path = format!(
                    "/api/v1/veco/repo/{enc}/-/wiki?path={}",
                    encode_segment(&slug)
                );
                if let Ok(pv) = self.call_json("GET", &page_path, caller, None).await {
                    content = s(&pv, "content");
                }
            }
            let title = {
                let t = s(&w, "title");
                if t.is_empty() {
                    slug.replace('-', " ")
                } else {
                    t
                }
            };
            let rendered = render_markdown_rich(&content, &MarkdownRenderCtx::default());
            pages.push(WikiPage {
                slug,
                title,
                html: Some(rendered.html),
                headings: rendered.headings,
                reading_mins: rendered.reading_mins,
                word_count: rendered.word_count,
                content,
                updated_by: s(&w, "updated_by"),
                updated_at: s(&w, "updated_at"),
            });
        }
        Ok(pages)
    }

    pub async fn save_wiki(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SaveWikiReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/wiki", encode_path_segments(repo));
        let body = serde_json::json!({
            "slug": req.slug,
            "content": req.content,
            "message": format!("update wiki page {}", req.title),
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("wiki page '{}' saved", req.slug),
            redirect: None,
        })
    }

    pub async fn delete_wiki(
        &self,
        caller: &Identity,
        repo: &str,
        slug: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/wiki?path={}",
            encode_path_segments(repo),
            encode_segment(slug)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("wiki page '{slug}' deleted"),
            redirect: None,
        })
    }

    pub async fn wiki_history(
        &self,
        caller: &Identity,
        repo: &str,
        slug: &str,
        limit: Option<u32>,
        commit: Option<&str>,
    ) -> BffResult<WikiHistoryResponse> {
        require_repo_path(repo)?;
        let clean_slug = slug.trim();
        if clean_slug.is_empty()
            || clean_slug.starts_with('/')
            || clean_slug.contains("..")
            || clean_slug.contains('\\')
            || clean_slug.chars().any(|c| c.is_control())
        {
            return Err(BffError::bad_request("invalid wiki slug"));
        }
        let lim = limit.unwrap_or(30).clamp(1, 200);
        let mut path = format!(
            "/api/v1/veco/repo/{}/-/wiki/history?slug={}&limit={lim}",
            encode_path_segments(repo),
            encode_segment(clean_slug),
        );
        if let Some(c) = commit.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("&commit=");
            path.push_str(&encode_segment(c));
        }
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_wiki_history(clean_slug, val))
    }

    pub async fn mirrors(&self, caller: &Identity, repo: &str) -> BffResult<Vec<MirrorLink>> {
        let path = format!("/api/v1/veco/repo/{}/-/mirrors", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "mirrors")
            .into_iter()
            .map(parse_mirror)
            .collect())
    }

    pub async fn save_mirror(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SaveMirrorReq,
    ) -> BffResult<ActionResult> {
        let enc = encode_path_segments(repo);
        let path = format!("/api/v1/veco/repo/{enc}/-/mirrors");
        let dir = match req.direction.as_str() {
            "two-way" | "two_way" | "both" => "both",
            "pull" => "pull",
            _ => "push",
        };
        let trimmed_url = req.url.trim();
        let existing = self.mirrors(caller, repo).await.unwrap_or_default();
        let matched = existing.iter().find(|m| m.url == trimmed_url);
        if let Some(m) = matched
            && !m.id.is_empty()
        {
            let del_path = format!(
                "/api/v1/veco/repo/{enc}/-/mirrors?id={}",
                encode_segment(&m.id)
            );
            let _ = self.call_json("DELETE", &del_path, caller, None).await;
        }
        let name = if !req.name.trim().is_empty() {
            req.name.trim().to_owned()
        } else if let Some(m) = matched
            && !m.name.is_empty()
        {
            m.name.clone()
        } else {
            derive_mirror_name(trimmed_url, &existing)
        };
        let body = serde_json::json!({ "name": name, "url": trimmed_url, "direction": dir });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("mirror {trimmed_url} saved ({name})"),
            redirect: None,
        })
    }

    pub async fn delete_mirror(
        &self,
        caller: &Identity,
        repo: &str,
        mirror_id: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/mirrors?id={}",
            encode_path_segments(repo),
            encode_segment(mirror_id)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: "mirror removed".to_owned(),
            redirect: None,
        })
    }

    pub async fn probe_mirror(
        &self,
        caller: &Identity,
        repo: &str,
        req: &ProbeMirrorReq,
    ) -> BffResult<MirrorProbeResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/mirrors/probe",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "url": req.url.trim() });
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(MirrorProbeResult {
            remote_url: {
                let u = s(&val, "remote_url");
                if u.is_empty() { req.url.clone() } else { u }
            },
            reachable: val
                .get("reachable")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            latency_ms: val.get("latency_ms").and_then(|n| n.as_u64()).unwrap_or(0),
            ref_count: val.get("ref_count").and_then(|n| n.as_u64()).unwrap_or(0),
            error: val.get("error").and_then(|v| v.as_str()).map(str::to_owned),
        })
    }

    pub async fn sync_mirror(&self, caller: &Identity, repo: &str) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/mirrors/sync",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({});
        let _ = self
            .call_json_long("POST", &path, caller, Some(&body))
            .await?;
        Ok(ActionResult {
            ok: true,
            message: "mirror sync triggered".to_owned(),
            redirect: None,
        })
    }

    pub async fn radicle(&self, caller: &Identity, repo: &str) -> BffResult<RadicleRepoState> {
        let enc = encode_path_segments(repo);
        let sum_path = format!("/api/v1/veco/repo/{enc}/-/summary");
        let rad_path = format!("/api/v1/veco/repo/{enc}/-/rad");
        let seeds_path = format!("/api/v1/veco/repo/{enc}/-/rad/seeds");
        let props_path = format!("/api/v1/veco/repo/{enc}/-/rad/proposals");
        let (sum_res, rad_res, status_res, seeds_res, props_res) = tokio::join!(
            self.call_json("GET", &sum_path, caller, None),
            self.call_json("GET", &rad_path, caller, None),
            self.call_json("GET", "/api/v1/veco/rad/status", caller, None),
            self.call_json("GET", &seeds_path, caller, None),
            self.call_json("GET", &props_path, caller, None),
        );
        let sum = sum_res?;
        let rad_detail = rad_res.ok();
        let global = status_res.unwrap_or_default();
        let mut st = parse_radicle_repo_state(&sum, rad_detail.as_ref(), &global);
        st.repo_seeds = seeds_res
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        st.proposals = props_res
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        st.total_seeds = st.repo_seeds.len();
        st.synced_seeds = st
            .repo_seeds
            .iter()
            .filter(|s| s.sync_status == "synced")
            .count();
        Ok(st)
    }

    pub async fn set_radicle_publish(
        &self,
        caller: &Identity,
        repo: &str,
        publish: bool,
        scope: Option<&str>,
    ) -> BffResult<ActionResult> {
        if publish {
            let summary = self.repo_summary(caller, repo).await?;
            ensure_radicle_publish_allowed(summary.private)?;
        }
        let op = if publish {
            "rad/publish"
        } else {
            "rad/unpublish"
        };
        let path = format!("/api/v1/veco/repo/{}/-/{op}", encode_path_segments(repo));
        let body = if publish {
            serde_json::json!({ "scope": scope })
        } else {
            serde_json::json!({})
        };
        let _ = self
            .call_json_long("POST", &path, caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: if publish {
                "published to Radicle"
            } else {
                "unpublished from Radicle"
            }
            .to_owned(),
            redirect: None,
        })
    }

    pub async fn radicle_set_threshold(
        &self,
        caller: &Identity,
        repo: &str,
        threshold: usize,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/rad/threshold",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "threshold": threshold });
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        let accepted = val
            .get("accepted")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        Ok(ActionResult {
            ok: true,
            message: if accepted {
                format!("delegate threshold set to {threshold}")
            } else {
                format!("proposed delegate threshold {threshold} (awaiting quorum)")
            },
            redirect: None,
        })
    }

    pub async fn radicle_act_proposal(
        &self,
        caller: &Identity,
        repo: &str,
        req: &RadicleProposalActionReq,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/rad/proposals",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "revision_id": req.revision_id.trim(),
            "action": req.action.trim(),
        });
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        let state_str = s(&val, "state");
        Ok(ActionResult {
            ok: true,
            message: format!("proposal {} -> {state_str}", req.action),
            redirect: None,
        })
    }

    pub async fn radicle_sync(&self, caller: &Identity, repo: &str) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/rad/sync",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "confirm": true });
        let val = self
            .call_json_long("POST", &path, caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        let message = match val.get("recovery").and_then(|v| v.as_str()) {
            Some("recovered_from_peers") => {
                "Recovered Radicle storage from peers and synced".to_owned()
            }
            Some("reinitialized") => "Reinitialized Radicle storage and synced".to_owned(),
            _ => "Radicle sync triggered".to_owned(),
        };
        Ok(ActionResult {
            ok: true,
            message,
            redirect: None,
        })
    }

    pub async fn radicle_delegate(
        &self,
        caller: &Identity,
        repo: &str,
        req: &RadicleDelegateReq,
    ) -> BffResult<ActionResult> {
        let did = req.did.trim();
        if did.is_empty() {
            return Err(BffError::bad_request("delegate DID is required"));
        }
        let action = match req.action.as_str() {
            "remove" | "rm" | "delete" => "remove",
            _ => "add",
        };
        let path = format!(
            "/api/v1/veco/repo/{}/-/rad/delegates",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "action": action, "did": did });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: if action == "remove" {
                format!("removed delegate {did}")
            } else {
                format!("added delegate {did}")
            },
            redirect: None,
        })
    }

    pub async fn radicle_node_details(&self, caller: &Identity) -> BffResult<RadicleNodeDetails> {
        let is_admin = caller.signed_in()
            && (caller.is_admin_for("veco")
                || caller.roles.contains("git_admin")
                || caller.roles.contains(&self.admin_group));
        let (status_res, repos_res, routing_res) = tokio::join!(
            self.call_json("GET", "/api/v1/veco/rad/status", caller, None),
            self.call_json("GET", "/api/v1/veco/rad/repos", caller, None),
            self.call_json("GET", "/api/v1/veco/rad/routing?limit=100", caller, None),
        );
        let status_val = status_res?;
        let mut status = parse_radicle_global_status(&status_val);
        if !is_admin {
            status.seeds.clear();
            status.followed_peers = 0;
            status.proxy = None;
            status.listen_addrs.clear();
            status.storage_bytes = 0;
            status.max_storage_bytes = None;
        }
        let repos: Vec<RadicleSeededRepoView> = repos_res
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let routing: Vec<RadicleRoutingEntryView> = routing_res
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let (sessions, following) = if is_admin {
            let (sess_res, follow_res) = tokio::join!(
                self.call_json("GET", "/api/v1/veco/rad/sessions", caller, None),
                self.call_json("GET", "/api/v1/veco/rad/following", caller, None),
            );
            (
                sess_res
                    .ok()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default(),
                follow_res
                    .ok()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default(),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        Ok(RadicleNodeDetails {
            status,
            sessions,
            repos,
            following,
            routing,
        })
    }

    pub async fn radicle_routing(
        &self,
        caller: &Identity,
        rid: Option<&str>,
        nid: Option<&str>,
        limit: Option<usize>,
    ) -> BffResult<Vec<RadicleRoutingEntryView>> {
        let mut qs = vec![format!("limit={}", limit.unwrap_or(100))];
        if let Some(r) = rid.filter(|x| !x.trim().is_empty()) {
            qs.push(format!("rid={}", encode_segment(r.trim())));
        }
        if let Some(n) = nid.filter(|x| !x.trim().is_empty()) {
            qs.push(format!("nid={}", encode_segment(n.trim())));
        }
        let path = format!("/api/v1/veco/rad/routing?{}", qs.join("&"));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(serde_json::from_value(val).unwrap_or_default())
    }

    pub async fn radicle_debug(&self, caller: &Identity) -> BffResult<serde_json::Value> {
        self.call_json("GET", "/api/v1/veco/rad/debug", caller, None)
            .await
    }

    pub async fn radicle_external_repo(
        &self,
        caller: &Identity,
        rid: &str,
        rev: Option<&str>,
    ) -> BffResult<RadicleExternalRepoDetail> {
        let trimmed_rid = rid.trim();
        if !trimmed_rid.starts_with("rad:z") || trimmed_rid.len() < 12 {
            return Err(BffError::bad_request("invalid Radicle RID"));
        }
        let rev_seg = rev
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("head");
        let actor = caller.user.as_deref().unwrap_or("anon");
        let cache_key = format!("veco:rad_ext:{actor}:{trimmed_rid}:{rev_seg}");
        if let Some(cached) = self
            .cache
            .get_json::<RadicleExternalRepoDetail>(&cache_key)
            .await
        {
            return Ok(cached);
        }

        let enc_rid = encode_segment(trimmed_rid);
        let enc_rev = encode_segment(rev_seg);
        let detail_p = format!("/api/v1/radicle/repos/{enc_rid}");
        let remotes_p = format!("/api/v1/radicle/repos/{enc_rid}/remotes");
        let readme_p = format!("/api/v1/radicle/repos/{enc_rid}/readme/{enc_rev}");
        let tree_p = format!("/api/v1/radicle/repos/{enc_rid}/tree/{enc_rev}");
        let commits_p = format!("/api/v1/radicle/repos/{enc_rid}/commits?rev={enc_rev}&perPage=30");
        let issues_p = format!("/api/v1/radicle/repos/{enc_rid}/issues");
        let patches_p = format!("/api/v1/radicle/repos/{enc_rid}/patches");
        let seeds_p = format!("/api/v1/veco/rad/repos/{enc_rid}/seeds");
        let status_p = "/api/v1/veco/rad/status";
        let seeded_p = "/api/v1/veco/rad/repos";

        let (
            detail_res,
            remotes_res,
            readme_res,
            tree_res,
            commits_res,
            issues_res,
            patches_res,
            seeds_res,
            status_res,
            seeded_res,
        ) = tokio::join!(
            self.call_json("GET", &detail_p, caller, None),
            self.call_json("GET", &remotes_p, caller, None),
            self.call_json("GET", &readme_p, caller, None),
            self.call_json("GET", &tree_p, caller, None),
            self.call_json("GET", &commits_p, caller, None),
            self.call_json("GET", &issues_p, caller, None),
            self.call_json("GET", &patches_p, caller, None),
            self.call_json("GET", &seeds_p, caller, None),
            self.call_json("GET", status_p, caller, None),
            self.call_json("GET", seeded_p, caller, None),
        );
        let detail = detail_res?;
        let status = status_res.unwrap_or_default();
        let proj_raw = detail
            .get("payloads")
            .and_then(|p| p.get("xyz.radicle.project"));
        let proj = proj_raw.and_then(|p| p.get("data")).or(proj_raw);
        let name = proj
            .map(|p| s(p, "name"))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| trimmed_rid.to_owned());
        let description = proj.map(|p| s(p, "description")).unwrap_or_default();
        let default_branch = proj
            .map(|p| s(p, "defaultBranch"))
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| "main".to_owned());
        let delegates: Vec<String> = detail
            .get("delegates")
            .and_then(|d| d.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        item.as_str()
                            .or_else(|| item.get("id").and_then(|v| v.as_str()))
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let threshold = detail
            .get("threshold")
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as usize;
        let visibility = detail
            .get("visibility")
            .and_then(|v| v.get("type").or(Some(v)))
            .and_then(|v| v.as_str())
            .unwrap_or("public")
            .to_owned();
        let head = detail
            .get("head")
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned);
        let seeding = detail.get("seeding").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let local_nid = status
            .get("nid")
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned);
        let public_base = public_veco_base_url(self.http_url.as_deref());
        let git_http_url = format!("{public_base}/{trimmed_rid}.git");

        let veco_path = seeded_res
            .ok()
            .and_then(|v| serde_json::from_value::<Vec<RadicleSeededRepoView>>(v).ok())
            .and_then(|list| {
                list.into_iter()
                    .find(|r| r.rid == trimmed_rid)
                    .and_then(|r| r.veco_path)
            });

        let readme_val = readme_res.ok();
        let readme_path = readme_val
            .as_ref()
            .and_then(|v| v.get("path"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let readme_content = readme_val
            .as_ref()
            .and_then(|v| v.get("content"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let readme_html = readme_content.as_deref().map(render_markdown_safe);

        let remotes: Vec<RadicleRemoteView> = remotes_res
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let tree = parse_radicle_tree(tree_res.ok().as_ref());
        let commits = parse_radicle_commits(commits_res.ok().as_ref());
        let issues = parse_radicle_issues(issues_res.ok().as_ref());
        let patches = parse_radicle_patches(patches_res.ok().as_ref());
        let seeds: Vec<RadicleRepoSeedStatusView> = seeds_res
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let out = RadicleExternalRepoDetail {
            rid: trimmed_rid.to_owned(),
            name,
            description,
            default_branch,
            head,
            delegates,
            threshold,
            visibility,
            seeding,
            local_nid,
            git_http_url,
            veco_path,
            readme_path,
            readme_content,
            readme_html,
            remotes,
            tree,
            commits,
            issues,
            patches,
            seeds,
        };
        if out.visibility != "private" {
            self.cache.put_json(cache_key, &out).await;
        }
        Ok(out)
    }

    pub async fn radicle_external_tree(
        &self,
        caller: &Identity,
        rid: &str,
        rev: Option<&str>,
        path: &str,
    ) -> BffResult<Vec<RadicleExternalTreeEntry>> {
        let trimmed_rid = rid.trim();
        if !trimmed_rid.starts_with("rad:z") || trimmed_rid.len() < 12 {
            return Err(BffError::bad_request("invalid Radicle RID"));
        }
        let enc_rid = encode_segment(trimmed_rid);
        let enc_rev = encode_segment(rev.filter(|s| !s.trim().is_empty()).unwrap_or("head"));
        let trimmed = path.trim().trim_matches('/');
        let url = if trimmed.is_empty() {
            format!("/api/v1/radicle/repos/{enc_rid}/tree/{enc_rev}")
        } else {
            format!(
                "/api/v1/radicle/repos/{enc_rid}/tree/{enc_rev}/{}",
                encode_path_segments(trimmed)
            )
        };
        let val = self.call_json("GET", &url, caller, None).await?;
        Ok(parse_radicle_tree(Some(&val)))
    }

    pub async fn radicle_external_blob(
        &self,
        caller: &Identity,
        rid: &str,
        rev: Option<&str>,
        path: &str,
    ) -> BffResult<RadicleExternalBlobView> {
        let trimmed_rid = rid.trim();
        if !trimmed_rid.starts_with("rad:z") || trimmed_rid.len() < 12 {
            return Err(BffError::bad_request("invalid Radicle RID"));
        }
        let enc_rid = encode_segment(trimmed_rid);
        let rev_fallback = rev.filter(|s| !s.trim().is_empty()).unwrap_or("head");
        let enc_rev = encode_segment(rev_fallback);
        let trimmed = path.trim().trim_matches('/');
        let url = format!(
            "/api/v1/radicle/repos/{enc_rid}/blob/{enc_rev}/{}",
            encode_path_segments(trimmed)
        );
        let val = self.call_json("GET", &url, caller, None).await?;
        let resolved_rev = {
            let r = s(&val, "rev");
            if r.is_empty() {
                rev_fallback.to_owned()
            } else {
                r
            }
        };
        Ok(RadicleExternalBlobView {
            path: s(&val, "path"),
            rev: resolved_rev,
            content: s_any(&val, &["content", "text"]),
            size: val.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
            binary: val
                .get("binary")
                .or_else(|| val.get("is_binary"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        })
    }

    pub async fn radicle_import_external(
        &self,
        caller: &Identity,
        rid: &str,
        req: &RadicleImportExternalReq,
    ) -> BffResult<ActionResult> {
        let target = req.target_path.trim();
        if target.is_empty() {
            return Err(BffError::bad_request("target repository path is required"));
        }
        let path = format!(
            "/api/v1/veco/rad/repos/{}/import",
            encode_segment(rid.trim())
        );
        let body = serde_json::json!({
            "target_path": target,
            "private": req.private,
        });
        let _ = self
            .call_json_long("POST", &path, caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("imported {rid} to {target}"),
            redirect: Some(format!("/{target}")),
        })
    }

    pub async fn radicle_seed_external(
        &self,
        caller: &Identity,
        req: &RadicleSeedExternalReq,
    ) -> BffResult<ActionResult> {
        let rid = req.rid.trim();
        if rid.is_empty() {
            return Err(BffError::bad_request("Radicle RID is required"));
        }
        let body = serde_json::json!({
            "rid": rid,
            "scope": req.scope,
            "fetch": req.fetch,
        });
        let val = self
            .call_json_long("POST", "/api/v1/veco/rad/seed", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        if req.fetch
            && let Some(fetch) = val.get("fetch").filter(|v| !v.is_null())
            && !fetch.get("ok").and_then(|v| v.as_bool()).unwrap_or(false)
        {
            let err = fetch
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("fetch did not succeed");
            return Ok(ActionResult {
                ok: false,
                message: format!("seeded {rid}, but fetch failed: {err}"),
                redirect: None,
            });
        }
        Ok(ActionResult {
            ok: true,
            message: format!("seeded {rid}"),
            redirect: None,
        })
    }

    pub async fn radicle_unseed_external(
        &self,
        caller: &Identity,
        rid: &str,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/rad/seed/{}", encode_segment(rid.trim()));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("unseeded {rid}"),
            redirect: None,
        })
    }

    pub async fn radicle_fetch_rid(
        &self,
        caller: &Identity,
        req: &RadicleFetchExternalReq,
    ) -> BffResult<ActionResult> {
        let rid = req.rid.trim();
        if rid.is_empty() {
            return Err(BffError::bad_request("Radicle RID is required"));
        }
        let body = serde_json::json!({ "rid": rid, "from": req.from });
        let val = self
            .call_json_long("POST", "/api/v1/veco/rad/fetch", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        let msg = if ok {
            let refs = val
                .get("updated_refs")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            format!("fetched {rid} ({refs} updated refs)")
        } else {
            val.get("error")
                .and_then(|v| v.as_str())
                .map(|e| format!("fetch failed: {e}"))
                .unwrap_or_else(|| format!("fetch failed for {rid}"))
        };
        Ok(ActionResult {
            ok,
            message: msg,
            redirect: None,
        })
    }

    pub async fn radicle_connect_peer(
        &self,
        caller: &Identity,
        req: &RadicleConnectPeerReq,
    ) -> BffResult<ActionResult> {
        let addr = req.addr.trim();
        if addr.is_empty() {
            return Err(BffError::bad_request("peer address is required"));
        }
        let body = serde_json::json!({ "addr": addr, "persistent": req.persistent });
        let _ = self
            .call_json_long("POST", "/api/v1/veco/rad/connect", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("connected to {addr}"),
            redirect: None,
        })
    }

    pub async fn radicle_disconnect_peer(
        &self,
        caller: &Identity,
        nid: &str,
    ) -> BffResult<ActionResult> {
        let body = serde_json::json!({ "nid": nid.trim() });
        let _ = self
            .call_json("POST", "/api/v1/veco/rad/disconnect", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("disconnected {nid}"),
            redirect: None,
        })
    }

    pub async fn radicle_follow_peer(
        &self,
        caller: &Identity,
        req: &RadicleFollowPeerReq,
    ) -> BffResult<ActionResult> {
        let nid = req.nid.trim();
        if nid.is_empty() {
            return Err(BffError::bad_request("peer Node ID is required"));
        }
        let body = serde_json::json!({ "nid": nid, "alias": req.alias });
        let _ = self
            .call_json("POST", "/api/v1/veco/rad/follow", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("following {nid}"),
            redirect: None,
        })
    }

    pub async fn radicle_unfollow_peer(
        &self,
        caller: &Identity,
        nid: &str,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/rad/follow/{}", encode_segment(nid.trim()));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("unfollowed {nid}"),
            redirect: None,
        })
    }

    pub async fn radicle_block_peer(
        &self,
        caller: &Identity,
        nid: &str,
    ) -> BffResult<ActionResult> {
        let body = serde_json::json!({ "nid": nid.trim() });
        let _ = self
            .call_json("POST", "/api/v1/veco/rad/block", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("blocked {nid}"),
            redirect: None,
        })
    }

    pub async fn radicle_announce_inventory(&self, caller: &Identity) -> BffResult<ActionResult> {
        let body = serde_json::json!({});
        let _ = self
            .call_json("POST", "/api/v1/veco/rad/inventory", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: "announced Radicle inventory to peers".to_owned(),
            redirect: None,
        })
    }

    pub async fn radicle_reconcile(
        &self,
        caller: &Identity,
        reinit_missing: bool,
    ) -> BffResult<ActionResult> {
        let body = serde_json::json!({ "reinit_missing": reinit_missing });
        let val = self
            .call_json_long("POST", "/api/v1/veco/rad/reconcile", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        let total = val
            .get("total_published")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let present = val
            .get("already_present")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let recovered = val
            .get("recovered_from_peers")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let reinit = val
            .get("reinitialized")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let pending = val
            .get("pending_peers")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let failed = val.get("failed").and_then(|v| v.as_u64()).unwrap_or(0);
        Ok(ActionResult {
            ok: failed == 0,
            message: format!(
                "Reconciled {total} repo(s): {present} present, {recovered} recovered, {reinit} reinitialized, {pending} pending, {failed} failed"
            ),
            redirect: None,
        })
    }

    pub async fn settings(&self, caller: &Identity, repo: &str) -> BffResult<RepoSettingsView> {
        let enc = encode_path_segments(repo);
        let sum_path = format!("/api/v1/veco/repo/{enc}/-/summary");
        let dk_path = format!("/api/v1/veco/repo/{enc}/-/deploy-keys");
        let mir_path = format!("/api/v1/veco/repo/{enc}/-/mirrors");
        let (sum_res, dk_res, mir_res, rad_res) = tokio::join!(
            self.call_json("GET", &sum_path, caller, None),
            self.call_json("GET", &dk_path, caller, None),
            self.call_json("GET", &mir_path, caller, None),
            self.radicle(caller, repo),
        );
        let sum = sum_res.unwrap_or_default();
        let rec = sum.get("repo").unwrap_or(&sum);
        let webhooks = arr_from(rec.get("webhooks").cloned(), "webhooks")
            .into_iter()
            .map(|w| RepoWebhook {
                id: s(&w, "id"),
                url: s(&w, "url"),
                events: s_arr(w.get("events")),
                active: w.get("active").and_then(|b| b.as_bool()).unwrap_or(true),
                last_status: w
                    .get("last_status")
                    .and_then(|n| n.as_u64())
                    .map(|n| n as u16),
            })
            .collect();
        let deploy_keys = arr_from(dk_res.ok(), "keys")
            .into_iter()
            .map(parse_ssh_key)
            .collect();
        let mirrors = arr_from(mir_res.ok(), "mirrors")
            .into_iter()
            .map(parse_mirror)
            .collect();
        let collaborators = parse_collaborators(rec);
        let branch_protections = parse_branch_protections(rec);
        let labels = parse_labels(rec);
        let milestones = parse_milestones(rec);
        Ok(RepoSettingsView {
            webhooks,
            deploy_keys,
            archived: rec
                .get("archived")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            private: rec
                .get("private")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            default_branch: rec
                .get("default_branch")
                .and_then(|v| v.as_str())
                .filter(|x| !x.is_empty())
                .unwrap_or("main")
                .to_owned(),
            description: s(rec, "description"),
            website: s(rec, "website"),
            topics: s_arr(rec.get("topics")),
            mirrors,
            radicle: rad_res.unwrap_or_default(),
            collaborators,
            branch_protections,
            labels,
            milestones,
        })
    }

    pub async fn add_webhook(
        &self,
        caller: &Identity,
        repo: &str,
        req: &AddWebhookReq,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/webhooks",
            encode_path_segments(repo)
        );
        let events = if req.events.is_empty() {
            vec!["push".to_owned()]
        } else {
            req.events.clone()
        };
        let mut payload = serde_json::Map::new();
        payload.insert("url".to_owned(), serde_json::json!(req.url.trim()));
        payload.insert("events".to_owned(), serde_json::json!(events));
        if let Some(sec) = req
            .secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("secret".to_owned(), serde_json::json!(sec));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "webhook added".to_owned(),
            redirect: None,
        })
    }

    pub async fn delete_webhook(
        &self,
        caller: &Identity,
        repo: &str,
        hook_id: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/webhooks?id={}",
            encode_path_segments(repo),
            encode_segment(hook_id)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: "webhook removed".to_owned(),
            redirect: None,
        })
    }

    pub async fn webhook_deliveries(
        &self,
        caller: &Identity,
        repo: &str,
        limit: u32,
    ) -> BffResult<Vec<WebhookDelivery>> {
        let lim = limit.clamp(1, 200);
        let path = format!(
            "/api/v1/veco/repo/{}/-/webhooks/deliveries?limit={lim}",
            encode_path_segments(repo)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "deliveries")
            .into_iter()
            .map(parse_webhook_delivery)
            .collect())
    }

    pub async fn test_webhook(
        &self,
        caller: &Identity,
        repo: &str,
        hook_id: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/webhooks/test",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": hook_id });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("test ping sent to webhook {hook_id}"),
            redirect: None,
        })
    }

    pub async fn replay_webhook(
        &self,
        caller: &Identity,
        repo: &str,
        delivery_id: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/webhooks/replay",
            encode_path_segments(repo),
        );
        let body = serde_json::json!({ "delivery_id": delivery_id });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("delivery {delivery_id} replayed"),
            redirect: None,
        })
    }

    pub async fn add_deploy_key(
        &self,
        caller: &Identity,
        repo: &str,
        req: &AddDeployKeyReq,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/deploy-keys",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "title": req.title.trim(),
            "key": req.key.trim(),
            "writable": req.writable,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "deploy key added".to_owned(),
            redirect: None,
        })
    }

    pub async fn delete_deploy_key(
        &self,
        caller: &Identity,
        repo: &str,
        key_id: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/deploy-keys?id={}",
            encode_path_segments(repo),
            encode_segment(key_id)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: "deploy key removed".to_owned(),
            redirect: None,
        })
    }

    pub async fn add_collaborator(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CollaboratorReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let user = req.username.trim();
        if user.is_empty() {
            return Err(BffError::bad_request("username is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/collaborators",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "username": user, "permission": req.permission });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("added collaborator {user}"),
            redirect: None,
        })
    }

    pub async fn remove_collaborator(
        &self,
        caller: &Identity,
        repo: &str,
        username: &str,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/collaborators/{}",
            encode_path_segments(repo),
            encode_segment(username)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("removed collaborator {username}"),
            redirect: None,
        })
    }

    pub async fn add_branch_protection(
        &self,
        caller: &Identity,
        repo: &str,
        req: &BranchProtectionReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let pattern = req.branch_pattern.trim();
        if pattern.is_empty() {
            return Err(BffError::bad_request("branch pattern is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/branch-protections",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({
            "branch_pattern": pattern,
            "block_force_push": req.block_force_push,
            "require_approvals": req.require_approvals,
            "require_ci": req.require_ci,
            "require_signed_commits": req.require_signed_commits,
            "require_codeowners": req.require_codeowners,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("branch protection '{pattern}' saved"),
            redirect: None,
        })
    }

    pub async fn delete_branch_protection(
        &self,
        caller: &Identity,
        repo: &str,
        rule_id: &str,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/branch-protections/{}",
            encode_path_segments(repo),
            encode_segment(rule_id)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: "branch protection removed".to_owned(),
            redirect: None,
        })
    }

    pub async fn create_label(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateLabelReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let name = req.name.trim();
        if name.is_empty() {
            return Err(BffError::bad_request("label name is required"));
        }
        let path = format!("/api/v1/veco/repo/{}/-/labels", encode_path_segments(repo));
        let body = serde_json::json!({
            "name": name,
            "color": if req.color.trim().is_empty() { "#6b7280" } else { req.color.trim() },
            "description": req.description.trim(),
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("label '{name}' created"),
            redirect: None,
        })
    }

    pub async fn delete_label(
        &self,
        caller: &Identity,
        repo: &str,
        name: &str,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/labels?name={}",
            encode_path_segments(repo),
            encode_segment(name)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("label '{name}' deleted"),
            redirect: None,
        })
    }

    pub async fn create_milestone(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateMilestoneReq,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let title = req.title.trim();
        if title.is_empty() {
            return Err(BffError::bad_request("milestone title is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/milestones",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "title": title, "due_on": req.due_on });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("milestone '{title}' created"),
            redirect: None,
        })
    }

    pub async fn delete_milestone(
        &self,
        caller: &Identity,
        repo: &str,
        title: &str,
    ) -> BffResult<ActionResult> {
        require_repo_path(repo)?;
        let path = format!(
            "/api/v1/veco/repo/{}/-/milestones?name={}",
            encode_path_segments(repo),
            encode_segment(title)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("milestone '{title}' deleted"),
            redirect: None,
        })
    }

    pub async fn update_user_profile(
        &self,
        caller: &Identity,
        req: &UpdateUserProfileReq,
    ) -> BffResult<ActionResult> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let path = format!("/api/v1/veco/users/{}/profile", encode_segment(user));
        let mut payload = serde_json::Map::new();
        if let Some(dn) = req
            .full_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("display_name".to_owned(), serde_json::json!(dn));
        }
        if let Some(bio) = &req.bio {
            payload.insert("bio".to_owned(), serde_json::json!(bio));
        }
        if let Some(location) = &req.location {
            payload.insert("location".to_owned(), serde_json::json!(location));
        }
        if let Some(website) = &req.website {
            payload.insert("website".to_owned(), serde_json::json!(website));
        }
        let body = serde_json::Value::Object(payload);
        let _ = self.call_json("PATCH", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: "profile updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn add_gpg_key(
        &self,
        caller: &Identity,
        req: &AddGpgKeyReq,
    ) -> BffResult<ActionResult> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let key_id = req.key_id.trim();
        let key = req.public_key.trim();
        if key_id.is_empty() || key.is_empty() {
            return Err(BffError::bad_request(
                "GPG key ID and public key are required",
            ));
        }
        let path = format!("/api/v1/veco/users/{}/gpg", encode_segment(user));
        let body = serde_json::json!({
            "key_id": key_id,
            "key": key,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: "GPG key added".to_owned(),
            redirect: None,
        })
    }

    pub async fn delete_gpg_key(&self, caller: &Identity, key_id: &str) -> BffResult<ActionResult> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let path = format!(
            "/api/v1/veco/users/{}/gpg/{}",
            encode_segment(user),
            encode_segment(key_id)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: "GPG key removed".to_owned(),
            redirect: None,
        })
    }

    pub async fn set_mirror_namespace(
        &self,
        caller: &Identity,
        req: &MirrorNamespaceReq,
    ) -> BffResult<ActionResult> {
        let owner = req.owner.trim();
        let ns = req.namespace.trim();
        if owner.is_empty() {
            return Err(BffError::bad_request("owner is required"));
        }
        let path = format!("/api/v1/veco/mirrors/namespace/{}", encode_segment(owner));
        let body = serde_json::json!({ "namespace": ns });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("mirror namespace updated for {owner}"),
            redirect: None,
        })
    }

    pub async fn trust_mirror_hostkey(
        &self,
        _caller: &Identity,
        req: &TrustHostkeyReq,
    ) -> BffResult<ActionResult> {
        let host = req.host.trim();
        let key_type = req.key_type.trim();
        let fp = req.fingerprint.trim();
        if host.is_empty() || key_type.is_empty() || fp.is_empty() {
            return Err(BffError::bad_request(
                "host, key_type, and fingerprint are required",
            ));
        }
        let Some(state_dir) = &self.state_dir else {
            return Err(BffError::bad_request(
                "Use veco mirror trust-hostkey to pin SSH host keys",
            ));
        };
        let path = state_dir.join("mirror").join("known_hosts");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| BffError::internal(format!("failed to create mirror dir: {e}")))?;
        }
        let line = format!("{host} {key_type} {fp}");
        let prev = std::fs::read_to_string(&path).unwrap_or_default();
        if !prev.lines().any(|l| l.trim() == line) {
            let mut next = prev;
            if !next.is_empty() && !next.ends_with('\n') {
                next.push('\n');
            }
            next.push_str(&line);
            next.push('\n');
            std::fs::write(&path, next)
                .map_err(|e| BffError::internal(format!("failed to write known_hosts: {e}")))?;
        }
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("trusted SSH host key for {host}"),
            redirect: None,
        })
    }

    pub async fn search(
        &self,
        caller: &Identity,
        opts: &SearchOptions,
    ) -> BffResult<Vec<SearchHit>> {
        let mut path = format!("/api/v1/veco/search?q={}", encode_segment(&opts.query));
        if let Some(repo) = opts
            .repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            path.push_str("&repo=");
            path.push_str(&encode_segment(repo));
        }
        if opts.commits {
            path.push_str("&commits=true");
        }
        if opts.regex {
            path.push_str("&regex=true");
        }
        if let Some(lim) = opts.limit {
            path.push_str(&format!("&limit={}", lim.clamp(1, 500)));
        }
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_search_hits(val))
    }

    pub async fn search_issues(
        &self,
        caller: &Identity,
        opts: &TrackerSearchOptions,
    ) -> BffResult<Vec<GlobalIssueItem>> {
        let path = build_tracker_search_path("/api/v1/veco/search/issues", opts);
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "issues")
            .into_iter()
            .map(|item| {
                let repo = {
                    let rp = s(&item, "repo_path");
                    if rp.is_empty() { s(&item, "repo") } else { rp }
                };
                GlobalIssueItem {
                    repo,
                    issue: parse_issue_item(&item),
                }
            })
            .collect())
    }

    pub async fn search_patches(
        &self,
        caller: &Identity,
        opts: &TrackerSearchOptions,
    ) -> BffResult<Vec<GlobalPatchItem>> {
        let path = build_tracker_search_path("/api/v1/veco/search/patches", opts);
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "patches")
            .into_iter()
            .map(|item| {
                let repo = {
                    let rp = s(&item, "repo_path");
                    if rp.is_empty() { s(&item, "repo") } else { rp }
                };
                GlobalPatchItem {
                    repo,
                    patch: parse_patch_item(&item, &[]),
                }
            })
            .collect())
    }

    pub async fn restore_trash(
        &self,
        caller: &Identity,
        id: &str,
        to: Option<&str>,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/trash/{}/restore", encode_segment(id));
        let body = match to.map(str::trim).filter(|s| !s.is_empty()) {
            Some(dst) => {
                if !validate_namespace_path(dst) {
                    return Err(BffError::bad_request("invalid destination repository path"));
                }
                serde_json::json!({ "to": dst })
            }
            None => serde_json::json!({}),
        };
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: match to.map(str::trim).filter(|s| !s.is_empty()) {
                Some(dst) => format!("trash item {id} restored to {dst}"),
                None => format!("trash item {id} restored"),
            },
            redirect: None,
        })
    }

    pub async fn purge_trash(&self, caller: &Identity, id: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/trash/{}/purge", encode_segment(id));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("trash item {id} permanently purged"),
            redirect: None,
        })
    }

    pub async fn acl_audit(
        &self,
        caller: &Identity,
        filter: &AclAuditFilter,
    ) -> BffResult<Vec<AclAuditEntry>> {
        let lim = filter.limit.unwrap_or(50).clamp(1, 500);
        let mut path = format!("/api/v1/veco/acl/audit?limit={lim}");
        if let Some(p) = filter
            .principal
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            path.push_str("&principal=");
            path.push_str(&encode_segment(p));
        }
        if let Some(p) = filter
            .path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            path.push_str("&path=");
            path.push_str(&encode_segment(p));
        }
        if let Some(a) = filter
            .action
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            path.push_str("&action=");
            path.push_str(&encode_segment(a));
        }
        if filter.denied_only {
            path.push_str("&denied_only=true");
        }
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_acl_audit(val))
    }

    pub async fn get_acl_policy(&self, caller: &Identity) -> BffResult<AclPolicyResponse> {
        let val = self
            .call_json("GET", "/api/v1/veco/acl/policy", caller, None)
            .await?;
        Ok(AclPolicyResponse {
            toml: s(&val, "toml"),
            policy: val
                .get("policy")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        })
    }

    pub async fn put_acl_policy(
        &self,
        caller: &Identity,
        req: &UpdateAclPolicyReq,
    ) -> BffResult<ActionResult> {
        let body = serde_json::json!({ "toml": req.toml });
        let _ = self
            .call_json("PUT", "/api/v1/veco/acl/policy", caller, Some(&body))
            .await?;
        Ok(ActionResult {
            ok: true,
            message: "ACL policy updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn check_acl(
        &self,
        caller: &Identity,
        req: &AclCheckReq,
    ) -> BffResult<AclCheckDecision> {
        let mut payload = serde_json::Map::new();
        payload.insert(
            "principal".to_owned(),
            serde_json::json!(req.principal.trim()),
        );
        payload.insert("action".to_owned(), serde_json::json!(req.action.trim()));
        payload.insert("path".to_owned(), serde_json::json!(req.path.trim()));
        if let Some(r) = req
            .ref_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload.insert("ref_name".to_owned(), serde_json::json!(r));
        }
        let body = serde_json::Value::Object(payload);
        let val = self
            .call_json("POST", "/api/v1/veco/acl/check", caller, Some(&body))
            .await?;
        Ok(parse_acl_decision(val))
    }

    pub async fn doctor(&self, caller: &Identity) -> BffResult<DoctorReport> {
        let (doc_res, stats_res) = tokio::join!(
            self.call_json("GET", "/api/v1/veco/doctor", caller, None),
            self.call_json("GET", "/api/v1/veco/stats", caller, None),
        );
        let doc = doc_res.unwrap_or_default();
        let stats: BTreeMap<String, serde_json::Value> = stats_res
            .ok()
            .and_then(|v| v.as_object().cloned())
            .map(|m| m.into_iter().collect())
            .unwrap_or_default();
        Ok(DoctorReport {
            ok: doc.get("ok").and_then(|b| b.as_bool()).unwrap_or(true),
            checks: arr_from(Some(doc), "checks"),
            stats,
        })
    }

    pub async fn create_pat(&self, caller: &Identity, req: &CreatePatReq) -> BffResult<CreatedPat> {
        let scopes = if req.scopes.is_empty() {
            vec!["repo:read".to_owned(), "repo:write".to_owned()]
        } else {
            req.scopes.clone()
        };
        let mut payload = serde_json::Map::new();
        payload.insert("name".to_owned(), serde_json::json!(req.name));
        payload.insert("scopes".to_owned(), serde_json::json!(scopes));
        if !req.repos.is_empty() {
            payload.insert("repos".to_owned(), serde_json::json!(req.repos));
        }
        if let Some(days) = req.expires_in_days
            && days > 0
        {
            payload.insert("expires_in_days".to_owned(), serde_json::json!(days));
            payload.insert("ttl_days".to_owned(), serde_json::json!(days));
        }
        let body = serde_json::Value::Object(payload);
        let val = self
            .call_json("POST", "/api/v1/veco/tokens", caller, Some(&body))
            .await?;
        let rec = val.get("record").unwrap_or(&val);
        Ok(CreatedPat {
            id: s(rec, "id"),
            name: req.name.clone(),
            token: s(&val, "token"),
            scopes,
            repos: req.repos.clone(),
        })
    }

    pub async fn revoke_pat(&self, caller: &Identity, id: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/tokens/{}", encode_segment(id));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: "access token revoked".to_owned(),
            redirect: None,
        })
    }

    pub async fn list_ssh_keys(&self, caller: &Identity) -> BffResult<Vec<SshKeyItem>> {
        let Some(user) = caller.user.as_deref() else {
            return Ok(Vec::new());
        };
        let path = format!("/api/v1/veco/users/{}/keys", encode_segment(user));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "keys")
            .into_iter()
            .map(parse_ssh_key)
            .collect())
    }

    pub async fn add_ssh_key(
        &self,
        caller: &Identity,
        req: &CreateSshKeyReq,
    ) -> BffResult<SshKeyItem> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let path = format!("/api/v1/veco/users/{}/keys", encode_segment(user));
        let body = serde_json::json!({ "title": req.title, "key": req.public_key });
        let val = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(parse_ssh_key(val))
    }

    pub async fn delete_ssh_key(&self, caller: &Identity, id: &str) -> BffResult<()> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let path = format!(
            "/api/v1/veco/users/{}/keys/{}",
            encode_segment(user),
            encode_segment(id)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// JSON Parsing Helpers
// ---------------------------------------------------------------------------

fn s(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| {
            x.as_str()
                .map(str::to_owned)
                .or_else(|| x.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_default()
}

fn s_any(v: &serde_json::Value, keys: &[&str]) -> String {
    for k in keys {
        let val = s(v, k);
        if !val.is_empty() {
            return val;
        }
    }
    String::new()
}

fn ts_field(v: &serde_json::Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(val) = v.get(*k) {
            if let Some(raw) = val.as_str() {
                if !raw.is_empty() {
                    if let Ok(num) = raw.parse::<i64>()
                        && num > 1_000_000_000
                    {
                        return epoch_to_iso(num);
                    }
                    return raw.to_owned();
                }
            } else if let Some(num) = val.as_i64() {
                let iso = epoch_to_iso(num);
                if !iso.is_empty() {
                    return iso;
                }
            }
        }
    }
    String::new()
}

#[derive(Default)]
struct SseLineParser {
    buf: Vec<u8>,
    event_name: String,
    event_id: String,
    data_lines: Vec<String>,
}

impl SseLineParser {
    fn push_bytes(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(nl) = self.buf.iter().position(|&b| b == b'\n') {
            let mut raw_line = &self.buf[..nl];
            if raw_line.last() == Some(&b'\r') {
                raw_line = &raw_line[..raw_line.len() - 1];
            }
            let line = String::from_utf8_lossy(raw_line).into_owned();
            self.buf.drain(..=nl);
            if line.is_empty() {
                if !self.data_lines.is_empty() || !self.event_name.is_empty() {
                    let mut ev = SseEvent::default().data(self.data_lines.join("\n"));
                    if !self.event_name.is_empty() {
                        ev = ev.event(std::mem::take(&mut self.event_name));
                    }
                    if !self.event_id.is_empty() {
                        ev = ev.id(std::mem::take(&mut self.event_id));
                    }
                    self.data_lines.clear();
                    out.push(ev);
                }
            } else if line.starts_with(':') {
                continue;
            } else if let Some(rest) = line.strip_prefix("event:") {
                self.event_name = rest.trim().to_owned();
            } else if let Some(rest) = line.strip_prefix("id:") {
                self.event_id = rest.trim().to_owned();
            } else if let Some(rest) = line.strip_prefix("data:") {
                self.data_lines.push(rest.trim_start().to_owned());
            }
        }
        out
    }
}

/// Enforces veco's hard rule: private repositories can never be published to Radicle.
pub fn ensure_radicle_publish_allowed(is_private: bool) -> BffResult<()> {
    if is_private {
        return Err(BffError::bad_request(
            "private repositories cannot be published to Radicle",
        ));
    }
    Ok(())
}

fn parse_radicle_global_status(rad_val: &serde_json::Value) -> RadicleGlobalStatus {
    RadicleGlobalStatus {
        enabled: rad_val
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        nid: rad_val
            .get("nid")
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned),
        node_online: rad_val
            .get("node_online")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        seeds: s_arr(rad_val.get("seeds")),
        seeding_policy: s(rad_val, "seeding_policy"),
        seeding_scope: s(rad_val, "seeding_scope"),
        external_addresses: s_arr(rad_val.get("external_addresses")),
        relay: s(rad_val, "relay"),
        onion_mode: s(rad_val, "onion_mode"),
        i2p_mode: s(rad_val, "i2p_mode"),
        proxy: rad_val
            .get("proxy")
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned),
        connected_peers: rad_val
            .get("connected_peers")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        inbound_peers: rad_val
            .get("inbound_peers")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        outbound_peers: rad_val
            .get("outbound_peers")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        seeded_repos: rad_val
            .get("seeded_repos")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        external_seeded_repos: rad_val
            .get("external_seeded_repos")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        followed_peers: rad_val
            .get("followed_peers")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        storage_bytes: rad_val
            .get("storage_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        max_storage_bytes: rad_val.get("max_storage_bytes").and_then(|v| v.as_u64()),
        routing_entries: rad_val
            .get("routing_entries")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        listen_addrs: s_arr(rad_val.get("listen_addrs")),
        pinned_repos: s_arr(rad_val.get("pinned_repos")),
    }
}

fn parse_radicle_tree(val: Option<&serde_json::Value>) -> Vec<RadicleExternalTreeEntry> {
    let Some(v) = val else {
        return Vec::new();
    };
    let arr = v
        .get("entries")
        .and_then(|e| e.as_array())
        .or_else(|| v.as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .map(|it| RadicleExternalTreeEntry {
            name: s(it, "name"),
            path: s(it, "path"),
            kind: s_any(it, &["kind", "type"]),
            oid: s(it, "oid"),
            size: it.get("size").and_then(|n| n.as_u64()).unwrap_or(0),
        })
        .collect()
}

fn parse_radicle_commits(val: Option<&serde_json::Value>) -> Vec<RadicleExternalCommit> {
    let Some(items) = val.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|it| {
            let oid = s_any(it, &["oid", "id"]);
            let short_oid = {
                let sh = s(it, "short_oid");
                if sh.is_empty() {
                    oid.chars().take(7).collect()
                } else {
                    sh
                }
            };
            RadicleExternalCommit {
                oid,
                short_oid,
                subject: s_any(it, &["subject", "summary"]),
                author_name: s_any(it, &["author_name", "author"]),
                committed_at: s_any(it, &["committed_at", "authored_at", "timestamp"]),
            }
        })
        .collect()
}

fn parse_radicle_issues(val: Option<&serde_json::Value>) -> Vec<RadicleHeartwoodIssueView> {
    let Some(items) = val.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|it| {
            let state = it
                .get("state")
                .and_then(|st| st.get("status").or(Some(st)))
                .and_then(|v| v.as_str())
                .unwrap_or("open")
                .to_owned();
            let author = it
                .get("author")
                .and_then(|a| a.get("id").or(Some(a)))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let comments: Vec<RadicleHeartwoodCommentView> = it
                .get("discussion")
                .or_else(|| it.get("comments"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|c| RadicleHeartwoodCommentView {
                            id: s(c, "id"),
                            author: c
                                .get("author")
                                .and_then(|a| a.get("id").or(Some(a)))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned(),
                            body: s(c, "body"),
                            timestamp: c.get("timestamp").and_then(|n| n.as_u64()).unwrap_or(0),
                        })
                        .collect()
                })
                .unwrap_or_default();
            RadicleHeartwoodIssueView {
                id: s(it, "id"),
                title: s(it, "title"),
                description: s(it, "description"),
                state,
                author,
                labels: s_arr(it.get("labels")),
                comments_count: it
                    .get("comments")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(comments.len()),
                timestamp: it.get("timestamp").and_then(|n| n.as_u64()).unwrap_or(0),
                comments,
            }
        })
        .collect()
}

fn parse_radicle_patches(val: Option<&serde_json::Value>) -> Vec<RadicleHeartwoodPatchView> {
    let Some(items) = val.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|it| {
            let state = it
                .get("state")
                .and_then(|st| st.get("status").or(Some(st)))
                .and_then(|v| v.as_str())
                .unwrap_or("open")
                .to_owned();
            let author = it
                .get("author")
                .and_then(|a| a.get("id").or(Some(a)))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let revisions: Vec<RadicleHeartwoodRevisionView> = it
                .get("revisions")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|rev| {
                            let reviews: Vec<RadicleHeartwoodReviewView> = rev
                                .get("reviews")
                                .and_then(|v| v.as_array())
                                .map(|rarr| {
                                    rarr.iter()
                                        .map(|rv| RadicleHeartwoodReviewView {
                                            id: s(rv, "id"),
                                            author: rv
                                                .get("author")
                                                .and_then(|a| a.get("id").or(Some(a)))
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("")
                                                .to_owned(),
                                            verdict: s(rv, "verdict"),
                                            summary: s(rv, "summary"),
                                            timestamp: rv
                                                .get("timestamp")
                                                .and_then(|n| n.as_u64())
                                                .unwrap_or(0),
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            RadicleHeartwoodRevisionView {
                                id: s(rev, "id"),
                                author: rev
                                    .get("author")
                                    .and_then(|a| a.get("id").or(Some(a)))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_owned(),
                                base: s(rev, "base"),
                                oid: s(rev, "oid"),
                                description: s(rev, "description"),
                                timestamp: rev
                                    .get("timestamp")
                                    .and_then(|n| n.as_u64())
                                    .unwrap_or(0),
                                reviews,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            RadicleHeartwoodPatchView {
                id: s(it, "id"),
                title: s(it, "title"),
                description: s(it, "description"),
                state,
                author,
                labels: s_arr(it.get("labels")),
                revisions_count: it
                    .get("revisions")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(revisions.len()),
                merges_count: it
                    .get("merges")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .or_else(|| {
                        it.get("merges")
                            .and_then(|v| v.as_u64())
                            .map(|n| n as usize)
                    })
                    .unwrap_or(0),
                timestamp: it.get("timestamp").and_then(|n| n.as_u64()).unwrap_or(0),
                revisions,
            }
        })
        .collect()
}

fn sanitize_raw_content_type(path: &str, upstream_ct: &str) -> String {
    let lower_path = path.to_ascii_lowercase();
    let lower_ct = upstream_ct.to_ascii_lowercase();
    if lower_path.ends_with(".html")
        || lower_path.ends_with(".htm")
        || lower_path.ends_with(".xhtml")
        || lower_path.ends_with(".svg")
        || lower_path.ends_with(".xml")
        || lower_path.ends_with(".js")
        || lower_path.ends_with(".mjs")
        || lower_ct.contains("html")
        || lower_ct.contains("svg")
        || lower_ct.contains("xml")
        || lower_ct.contains("javascript")
    {
        "text/plain; charset=utf-8".to_owned()
    } else {
        upstream_ct.to_owned()
    }
}

fn public_veco_base_url(http_url: Option<&str>) -> String {
    if let Ok(pub_url) = std::env::var("VECO_PUBLIC_URL") {
        let trimmed = pub_url.trim().trim_end_matches('/');
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return trimmed.to_owned();
        }
    }
    if let Some(u) = http_url.map(|s| s.trim().trim_end_matches('/')) {
        let low = u.to_ascii_lowercase();
        let is_internal = low.contains("://127.")
            || low.contains("://localhost")
            || low.contains("://[::1]")
            || low.contains("://10.")
            || low.contains("://192.168.")
            || low.contains("://172.");
        if low.starts_with("https://") && !is_internal {
            return u.to_owned();
        }
    }
    "https://veco.bresilla.com".to_owned()
}

fn parse_radicle_repo_state(
    sum: &serde_json::Value,
    rad_detail: Option<&serde_json::Value>,
    global: &serde_json::Value,
) -> RadicleRepoState {
    let rec = sum.get("repo").unwrap_or(sum);
    let is_private = rec
        .get("private")
        .and_then(|b| b.as_bool())
        .or_else(|| {
            rad_detail
                .and_then(|d| d.get("private"))
                .and_then(|b| b.as_bool())
        })
        .unwrap_or(false);
    let rec_rad = rec.get("radicle");
    let detail_rad = rad_detail.and_then(|d| {
        d.get("repo")
            .filter(|v| v.is_object())
            .or_else(|| d.get("radicle").filter(|v| v.is_object()))
            .or_else(|| {
                if d.get("published").is_some() || d.get("rid").is_some() {
                    Some(d)
                } else {
                    None
                }
            })
    });
    let rad = detail_rad.or(rec_rad);
    let raw_published = detail_rad
        .and_then(|r| r.get("published"))
        .or_else(|| rec_rad.and_then(|r| r.get("published")))
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let published = !is_private && raw_published;
    let rid = if is_private {
        None
    } else {
        detail_rad
            .and_then(|r| r.get("rid"))
            .or_else(|| rec_rad.and_then(|r| r.get("rid")))
            .or_else(|| rec.get("rid"))
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned)
    };
    let cobs = rad_detail
        .and_then(|d| d.get("cobs"))
        .or_else(|| rad.and_then(|r| r.get("cobs")));
    let issues_cob_count = cobs
        .and_then(|c| c.get("issues"))
        .or_else(|| {
            detail_rad.and_then(|r| {
                r.get("issue_count")
                    .or_else(|| r.get("issues_cob_count"))
                    .or_else(|| r.get("issues_count"))
            })
        })
        .or_else(|| {
            rec_rad.and_then(|r| {
                r.get("issue_count")
                    .or_else(|| r.get("issues_cob_count"))
                    .or_else(|| r.get("issues_count"))
            })
        })
        .and_then(|n| n.as_u64())
        .unwrap_or(0);
    let patches_cob_count = cobs
        .and_then(|c| c.get("patches"))
        .or_else(|| {
            detail_rad.and_then(|r| {
                r.get("patch_count")
                    .or_else(|| r.get("patches_cob_count"))
                    .or_else(|| r.get("patches_count"))
            })
        })
        .or_else(|| {
            rec_rad.and_then(|r| {
                r.get("patch_count")
                    .or_else(|| r.get("patches_cob_count"))
                    .or_else(|| r.get("patches_count"))
            })
        })
        .and_then(|n| n.as_u64())
        .unwrap_or(0);
    let last_sync = detail_rad
        .map(|r| ts_field(r, &["last_sync_at", "last_sync"]))
        .filter(|x| !x.is_empty())
        .or_else(|| {
            rec_rad
                .map(|r| ts_field(r, &["last_sync_at", "last_sync"]))
                .filter(|x| !x.is_empty())
        });
    let scope = detail_rad
        .and_then(|r| r.get("scope"))
        .or_else(|| rec_rad.and_then(|r| r.get("scope")))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| global.get("seeding_scope").and_then(|v| v.as_str()))
        .unwrap_or("all")
        .to_owned();
    let delegates = {
        let d = s_arr(detail_rad.and_then(|r| r.get("delegates")));
        if d.is_empty() {
            s_arr(rec_rad.and_then(|r| r.get("delegates")))
        } else {
            d
        }
    };
    let threshold = detail_rad
        .and_then(|r| r.get("threshold"))
        .or_else(|| rec_rad.and_then(|r| r.get("threshold")))
        .and_then(|n| n.as_u64())
        .map(|n| (n as usize).max(1))
        .unwrap_or(1);
    let in_storage = detail_rad
        .and_then(|r| r.get("in_storage"))
        .and_then(|b| b.as_bool())
        .unwrap_or(published);
    RadicleRepoState {
        publish: published,
        scope,
        rid,
        published,
        private: is_private,
        delegates,
        last_sync_at: last_sync,
        seeds: s_arr(global.get("seeds")),
        node_online: global
            .get("node_online")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        issues_cob_count,
        patches_cob_count,
        threshold,
        repo_seeds: Vec::new(),
        proposals: Vec::new(),
        synced_seeds: 0,
        total_seeds: 0,
        in_storage,
    }
}

fn parse_file_diff(f: &serde_json::Value) -> PatchFileDiff {
    PatchFileDiff {
        path: s_any(f, &["path", "new_path", "old_path"]),
        status: {
            let st = s(f, "status");
            if st.is_empty() {
                "modified".to_owned()
            } else {
                st
            }
        },
        additions: f.get("additions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        deletions: f.get("deletions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        patch: s_any(f, &["patch", "diff"]),
    }
}

fn parse_commit_signature(v: &serde_json::Value) -> Option<CommitSignature> {
    let sig = v.get("signature").unwrap_or(v);
    let obj = sig.as_object()?;
    let status = s_any(sig, &["status", "state"]);
    let verified = obj
        .get("verified")
        .or_else(|| obj.get("valid"))
        .and_then(|b| b.as_bool())
        .unwrap_or_else(|| {
            matches!(
                status.to_ascii_lowercase().as_str(),
                "verified" | "good" | "valid"
            )
        });
    let kind = s_any(sig, &["kind", "type", "format"]);
    let key_id = s_any(sig, &["key_id", "key"]);
    let fingerprint = s_any(sig, &["fingerprint", "key_fingerprint"]);
    let signer = s_any(sig, &["signer", "user", "identity"]);
    let reason = s_any(sig, &["reason", "message", "error"]);
    let kind_is_present =
        !kind.is_empty() && !matches!(kind.to_ascii_lowercase().as_str(), "none" | "unsigned");
    let reason_low = reason.to_ascii_lowercase();
    let reason_indicates_unsigned =
        reason_low.contains("unsigned") || reason_low.contains("no signature");
    let has_failure_indicator = !fingerprint.is_empty()
        || !key_id.is_empty()
        || !signer.is_empty()
        || kind_is_present
        || (!reason.is_empty() && !reason_indicates_unsigned);
    if status.is_empty() && !verified && !has_failure_indicator && reason.is_empty() {
        return None;
    }
    let resolved_status = if !status.is_empty() {
        status
    } else if verified {
        "verified".to_owned()
    } else if has_failure_indicator {
        "unverified".to_owned()
    } else {
        "unsigned".to_owned()
    };
    Some(CommitSignature {
        status: resolved_status,
        verified,
        kind: if kind_is_present { kind } else { String::new() },
        key_id,
        fingerprint,
        signer,
        reason,
    })
}

fn parse_commit_detail(val: serde_json::Value) -> GitCommitItem {
    let commit_obj = val.get("commit").cloned().unwrap_or_else(|| val.clone());
    let mut item = parse_commit(commit_obj);
    let mut files: Vec<PatchFileDiff> = val
        .get("files")
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().map(parse_file_diff).collect())
        .unwrap_or_default();
    let raw_diff = val
        .get("diff")
        .and_then(|x| x.as_str())
        .map(str::to_owned)
        .or_else(|| item.diff.clone());
    if files.is_empty()
        && let Some(ref d) = raw_diff
        && !d.trim().is_empty()
    {
        files = split_unified_diff(d);
    }
    let combined_diff = match raw_diff {
        Some(d) if !d.trim().is_empty() => Some(d),
        _ if !files.is_empty() => {
            let mut joined = String::new();
            for f in &files {
                if !f.patch.trim().is_empty() {
                    if !joined.is_empty() {
                        joined.push('\n');
                    }
                    if !f.patch.starts_with("diff --git ") {
                        joined.push_str(&format!("diff --git a/{0} b/{0}\n", f.path));
                    }
                    joined.push_str(&f.patch);
                }
            }
            if joined.is_empty() {
                None
            } else {
                Some(joined)
            }
        }
        _ => None,
    };
    if !files.is_empty() {
        item.files_changed = files.len() as u32;
    }
    if let Some(ta) = val.get("total_additions").and_then(|n| n.as_u64()) {
        item.additions = ta as u32;
    } else if item.additions == 0 {
        item.additions = files.iter().map(|f| f.additions).sum();
    }
    if let Some(td) = val.get("total_deletions").and_then(|n| n.as_u64()) {
        item.deletions = td as u32;
    } else if item.deletions == 0 {
        item.deletions = files.iter().map(|f| f.deletions).sum();
    }
    if let Some(sig) = val
        .get("signature")
        .and_then(parse_commit_signature)
        .or_else(|| {
            val.get("commit")
                .and_then(|c| c.get("signature"))
                .and_then(parse_commit_signature)
        })
    {
        item.verified = sig.verified;
        item.signature = Some(sig);
    }
    item.files = files;
    item.diff = combined_diff;
    item.jj_conflicts = parse_jj_conflicts(val.get("jj_conflicts"));
    item
}

fn parse_compare_result(base: &str, head: &str, val: serde_json::Value) -> CompareResult {
    let commits: Vec<GitCommitItem> = val
        .get("commits")
        .or_else(|| val.get("ahead_commits"))
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().cloned().map(parse_commit).collect())
        .unwrap_or_default();
    let raw_diff = val
        .get("diff")
        .and_then(|d| d.as_str())
        .unwrap_or("")
        .to_owned();
    let mut files: Vec<PatchFileDiff> = val
        .get("files")
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().map(parse_file_diff).collect())
        .unwrap_or_default();
    if files.is_empty() && !raw_diff.trim().is_empty() {
        files = split_unified_diff(&raw_diff);
    }
    let total_additions = val
        .get("total_additions")
        .and_then(|n| n.as_u64())
        .map(|n| n as u32)
        .unwrap_or_else(|| files.iter().map(|f| f.additions).sum());
    let total_deletions = val
        .get("total_deletions")
        .and_then(|n| n.as_u64())
        .map(|n| n as u32)
        .unwrap_or_else(|| files.iter().map(|f| f.deletions).sum());
    CompareResult {
        base: {
            let b = s_any(&val, &["base", "base_oid"]);
            if b.is_empty() { base.to_owned() } else { b }
        },
        head: {
            let h = s_any(&val, &["head", "head_oid"]);
            if h.is_empty() { head.to_owned() } else { h }
        },
        commits,
        files,
        diff: raw_diff,
        total_additions,
        total_deletions,
    }
}

fn parse_blame_lines(val: serde_json::Value) -> Vec<BlameLine> {
    arr_from(Some(val), "lines")
        .into_iter()
        .enumerate()
        .map(|(i, l)| BlameLine {
            line_no: l
                .get("line_no")
                .or_else(|| l.get("line"))
                .and_then(|n| n.as_u64())
                .unwrap_or(i as u64 + 1) as u32,
            sha: s_any(&l, &["commit_oid", "sha", "oid"]),
            author: s_any(&l, &["author", "author_name"]),
            date: ts_field(&l, &["timestamp", "date", "authored_at"]),
            content: s_any(&l, &["content", "text"]),
        })
        .collect()
}

fn parse_search_hits(val: serde_json::Value) -> Vec<SearchHit> {
    arr_from(Some(val), "hits")
        .into_iter()
        .map(|h| {
            let kind = {
                let k = s(&h, "kind");
                if k.is_empty() {
                    if !s_any(&h, &["commit_oid", "sha"]).is_empty() && s(&h, "location").is_empty()
                    {
                        "commit".to_owned()
                    } else {
                        "code".to_owned()
                    }
                } else {
                    k
                }
            };
            SearchHit {
                repo: s(&h, "repo"),
                path: s_any(&h, &["location", "path"]),
                line_no: h
                    .get("line_no")
                    .or_else(|| h.get("line"))
                    .and_then(|n| n.as_u64())
                    .unwrap_or(1) as u32,
                snippet: s_any(&h, &["snippet", "text", "message"]),
                kind,
                commit_oid: s_any(&h, &["commit_oid", "sha", "oid"]),
            }
        })
        .collect()
}

fn parse_acl_audit(val: serde_json::Value) -> Vec<AclAuditEntry> {
    arr_from(Some(val), "entries")
        .into_iter()
        .map(|e| AclAuditEntry {
            at: ts_field(&e, &["timestamp", "at"]),
            actor: s_any(&e, &["principal", "actor"]),
            action: s(&e, "action"),
            resource: s_any(&e, &["path", "resource"]),
            allowed: e.get("allowed").and_then(|b| b.as_bool()).unwrap_or(false),
            reason: s(&e, "reason"),
        })
        .collect()
}

fn parse_trash_entries(val: Option<serde_json::Value>) -> Vec<TrashEntry> {
    arr_from(val, "trash")
        .into_iter()
        .map(|t| TrashEntry {
            id: s(&t, "id"),
            full_name: s_any(&t, &["original_path", "full_name", "path"]),
            deleted_at: ts_field(&t, &["deleted_at", "timestamp"]),
            deleted_by: s(&t, "deleted_by"),
        })
        .collect()
}

fn parse_acl_decision(val: serde_json::Value) -> AclCheckDecision {
    let d = val.get("decision").unwrap_or(&val);
    let trace = d
        .get("trace")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|step| AclTraceStep {
                    source: s(step, "source"),
                    outcome: s(step, "outcome"),
                    detail: s(step, "detail"),
                })
                .collect()
        })
        .unwrap_or_default();
    AclCheckDecision {
        allowed: d.get("allowed").and_then(|b| b.as_bool()).unwrap_or(false),
        reason: s(d, "reason"),
        requirements: s_arr(d.get("requirements")),
        trace,
        effective_path: s(d, "effective_path"),
    }
}

fn parse_tags(val: serde_json::Value) -> Vec<TagInfo> {
    arr_from(Some(val), "tags")
        .into_iter()
        .filter_map(|t| {
            if let Some(name) = t.as_str() {
                return Some(TagInfo {
                    name: name.to_owned(),
                    ..Default::default()
                });
            }
            let name = s(&t, "name");
            if name.is_empty() {
                return None;
            }
            let tagger = t
                .get("tagger")
                .and_then(|tg| {
                    tg.as_str()
                        .map(str::to_owned)
                        .or_else(|| tg.get("name").and_then(|n| n.as_str()).map(str::to_owned))
                })
                .unwrap_or_default();
            let signature = t.get("signature").and_then(parse_commit_signature);
            let verified = signature
                .as_ref()
                .map(|sig| sig.verified)
                .or_else(|| t.get("verified").and_then(|b| b.as_bool()))
                .unwrap_or(false);
            Some(TagInfo {
                name,
                tag_oid: s_any(&t, &["tag_oid", "oid"]),
                target_commit_oid: s_any(&t, &["target_commit_oid", "commit_oid", "target"]),
                is_annotated: t
                    .get("is_annotated")
                    .and_then(|b| b.as_bool())
                    .unwrap_or_else(|| !s(&t, "message").is_empty()),
                message: s(&t, "message"),
                tagger,
                timestamp: ts_field(&t, &["timestamp", "date", "created_at"]),
                verified,
                signature,
            })
        })
        .collect()
}

fn parse_release_link(l: serde_json::Value) -> ReleaseLink {
    ReleaseLink {
        id: s(&l, "id"),
        tag: s_any(&l, &["tag", "tag_name"]),
        name: s(&l, "name"),
        url: s(&l, "url"),
        sha256: s(&l, "sha256"),
        size: l.get("size").and_then(|n| n.as_u64()).unwrap_or(0),
        content_type: s(&l, "content_type"),
        platform: s(&l, "platform"),
    }
}

fn parse_webhook_delivery(d: serde_json::Value) -> WebhookDelivery {
    let status_code = d
        .get("status_code")
        .or_else(|| d.get("status"))
        .and_then(|n| n.as_u64())
        .map(|n| n as u16);
    let success = d
        .get("success")
        .or_else(|| d.get("ok"))
        .and_then(|b| b.as_bool())
        .unwrap_or_else(|| status_code.is_some_and(|c| (200..300).contains(&c)));
    WebhookDelivery {
        id: s_any(&d, &["id", "delivery_id"]),
        webhook_id: s(&d, "webhook_id"),
        event: s(&d, "event"),
        status_code,
        success,
        timestamp: ts_field(&d, &["timestamp", "delivered_at", "created_at"]),
        error: s_any(&d, &["error", "message"]),
    }
}

fn parse_patch_mergeability(val: serde_json::Value) -> PatchMergeability {
    PatchMergeability {
        mergeable: val
            .get("mergeable")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        conflicts: s_arr(val.get("conflicts")),
        reason: s_any(&val, &["reason", "message", "error"]),
    }
}

fn s_arr(v: Option<&serde_json::Value>) -> Vec<String> {
    v.and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn arr_from(val: Option<serde_json::Value>, key: &str) -> Vec<serde_json::Value> {
    val.and_then(|v| {
        v.as_array()
            .or_else(|| v.get(key).and_then(|a| a.as_array()))
            .cloned()
    })
    .unwrap_or_default()
}

fn parse_ssh_key(k: serde_json::Value) -> SshKeyItem {
    let pubkey = k
        .get("public_key")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let key_type = {
        let kt = s(&k, "key_type");
        if kt.is_empty() {
            pubkey
                .as_deref()
                .and_then(|p| p.split_whitespace().next())
                .unwrap_or("ssh")
                .to_owned()
        } else {
            kt
        }
    };
    SshKeyItem {
        id: s(&k, "id"),
        title: s(&k, "title"),
        fingerprint: s(&k, "fingerprint"),
        key_type,
        public_key: pubkey,
        created_at: k
            .get("created_at")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        last_used_at: k
            .get("last_used_at")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
    }
}

fn parse_mirror(raw: serde_json::Value) -> MirrorLink {
    let (key_name, m) = if let Some(arr) = raw.as_array()
        && arr.len() >= 2
    {
        (arr[0].as_str().unwrap_or("").to_owned(), arr[1].clone())
    } else {
        (String::new(), raw)
    };
    let mode = {
        let md = s(&m, "mode");
        if md.is_empty() {
            match s(&m, "direction").as_str() {
                "two_way" | "both" => "two-way".to_owned(),
                other => other.replace('_', "-"),
            }
        } else {
            md
        }
    };
    let status = {
        let st = s(&m, "status");
        if st.is_empty() {
            match s(&m, "state").as_str() {
                "synced" => "ok".to_owned(),
                "error" => "unreachable".to_owned(),
                "idle" | "behind" => "pending".to_owned(),
                other => other.to_owned(),
            }
        } else {
            st
        }
    };
    MirrorLink {
        id: s(&m, "id"),
        name: {
            let n = s(&m, "name");
            if n.is_empty() { key_name } else { n }
        },
        url: {
            let u = s(&m, "url");
            if u.is_empty() { s(&m, "remote_url") } else { u }
        },
        mode,
        status,
        enabled: m.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true),
        message: {
            let msg = s(&m, "message");
            if msg.is_empty() {
                s(&m, "last_error")
            } else {
                msg
            }
        },
        last_sync: m
            .get("last_sync")
            .or_else(|| m.get("last_sync_at"))
            .and_then(|v| v.as_str())
            .map(str::to_owned),
    }
}

fn parse_org(o: serde_json::Value) -> GitOrgSummary {
    let name = s(&o, "name");
    let mut members: Vec<String> = Vec::new();
    let mut owners: Vec<String> = Vec::new();
    if let Some(arr) = o.get("members").and_then(|a| a.as_array()) {
        for x in arr {
            if let Some(u) = x.as_str() {
                members.push(u.to_owned());
            } else if let Some(u) = x.get("username").and_then(|v| v.as_str()) {
                members.push(u.to_owned());
                if x.get("role").and_then(|r| r.as_str()) == Some("owner") {
                    owners.push(u.to_owned());
                }
            }
        }
    }
    let mut teams: Vec<OrgTeam> = o
        .get("teams")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|t| OrgTeam {
                    name: s(t, "name"),
                    permission: {
                        let p = s(t, "permission");
                        if p.is_empty() { "read".to_owned() } else { p }
                    },
                    members: s_arr(t.get("members")),
                })
                .collect()
        })
        .unwrap_or_default();
    if !owners.is_empty()
        && !teams
            .iter()
            .any(|t| t.permission == "admin" || t.name.eq_ignore_ascii_case("owners"))
    {
        teams.insert(
            0,
            OrgTeam {
                name: "Owners".to_owned(),
                permission: "admin".to_owned(),
                members: owners,
            },
        );
    }
    GitOrgSummary {
        full_name: {
            let dn = s(&o, "display_name");
            if !dn.is_empty() {
                dn
            } else {
                let fnm = s(&o, "full_name");
                if !fnm.is_empty() { fnm } else { name.clone() }
            }
        },
        name,
        description: s(&o, "description"),
        website: s(&o, "website"),
        visibility: {
            let v = s(&o, "visibility");
            if v.is_empty() { "public".to_owned() } else { v }
        },
        mirror_namespace: o
            .get("mirror_namespace")
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned),
        members,
        teams,
        has_repo: o.get("has_repo").and_then(|b| b.as_bool()).unwrap_or(false),
    }
}

fn parse_user(u: serde_json::Value) -> GitUserSummary {
    let username = s(&u, "username");
    let gpg_keys = u
        .get("gpg_keys")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|g| GpgKeyItem {
                    id: s(g, "id"),
                    key_id: s(g, "key_id"),
                    public_key: s(g, "public_key"),
                    created_at: s(g, "created_at"),
                })
                .collect()
        })
        .unwrap_or_default();
    GitUserSummary {
        full_name: {
            let dn = s(&u, "display_name");
            if !dn.is_empty() {
                dn
            } else {
                let fnm = s(&u, "full_name");
                if !fnm.is_empty() {
                    fnm
                } else {
                    username.clone()
                }
            }
        },
        username,
        email: s(&u, "email"),
        bio: s(&u, "bio"),
        location: s(&u, "location"),
        website: s(&u, "website"),
        is_admin: u.get("is_admin").and_then(|b| b.as_bool()).unwrap_or(false),
        radicle_did: u
            .get("radicle_did")
            .or_else(|| u.get("did"))
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned),
        mirror_namespace: u
            .get("mirror_namespace")
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned),
        gpg_keys,
        has_repo: u.get("has_repo").and_then(|b| b.as_bool()).unwrap_or(false),
        created_at: s(&u, "created_at"),
    }
}

fn parse_repo_summary(v: serde_json::Value, caller: Option<&str>) -> GitRepoSummary {
    let rec = v.get("repo").unwrap_or(&v);
    let raw_path = rec
        .get("path")
        .or_else(|| rec.get("full_name"))
        .and_then(|x| x.as_str())
        .map(|x| x.trim_matches('/'))
        .filter(|x| !x.is_empty());

    let (owner, name, full_name) = if let Some(p) = raw_path {
        if let Some((o, n)) = p.rsplit_once('/') {
            (o.to_owned(), n.to_owned(), p.to_owned())
        } else {
            (String::new(), p.to_owned(), p.to_owned())
        }
    } else {
        let o = s(rec, "owner");
        let n = s(rec, "name");
        let f = if o.is_empty() {
            n.clone()
        } else {
            format!("{o}/{n}")
        };
        (o, n, f)
    };

    let is_root_repo = !full_name.contains('/');

    let mut lang_map: BTreeMap<String, u64> = BTreeMap::new();
    let mut lang_colors: BTreeMap<String, String> = BTreeMap::new();
    let lang_src = v.get("languages").or_else(|| rec.get("languages"));
    if let Some(obj) = lang_src.and_then(|l| l.as_object()) {
        for (k, val) in obj {
            if let Some(n) = val.as_u64() {
                lang_map.insert(k.clone(), n);
            }
        }
    } else if let Some(arr) = lang_src.and_then(|l| l.as_array()) {
        for item in arr {
            if let (Some(lang), Some(bytes)) = (
                item.get("language")
                    .or_else(|| item.get("name"))
                    .and_then(|x| x.as_str()),
                item.get("bytes").and_then(|x| x.as_u64()),
            ) {
                lang_map.insert(lang.to_owned(), bytes);
                if let Some(color) = item
                    .get("color")
                    .and_then(|x| x.as_str())
                    .filter(|c| !c.is_empty())
                {
                    lang_colors.insert(lang.to_owned(), color.to_owned());
                }
            }
        }
    }
    let mut languages = compute_language_shares(&lang_map);
    for share in &mut languages {
        if let Some(color) = lang_colors.get(&share.name) {
            share.color = color.clone();
        }
    }
    if languages.is_empty()
        && let Some(primary) = rec
            .get("primary_language")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
    {
        let color = rec
            .get("primary_language_color")
            .and_then(|x| x.as_str())
            .filter(|c| !c.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| crate::protocol::language_color(primary).to_owned());
        languages.push(crate::protocol::LanguageShare {
            name: primary.to_owned(),
            bytes: 1,
            percent: 100.0,
            color,
        });
    }

    let (stars, starred) = match rec.get("stars") {
        Some(serde_json::Value::Array(arr)) => {
            let is_starred = caller.is_some_and(|u| {
                arr.iter()
                    .any(|x| x.as_str().is_some_and(|s| s.eq_ignore_ascii_case(u)))
            });
            (arr.len() as u64, is_starred)
        }
        Some(st) => (
            st.as_u64().unwrap_or(0),
            rec.get("starred")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
        ),
        None => (0, false),
    };

    let (watchers, watching) = match rec.get("watchers") {
        Some(serde_json::Value::Array(arr)) => {
            let is_watching = caller.is_some_and(|u| {
                arr.iter()
                    .any(|x| x.as_str().is_some_and(|s| s.eq_ignore_ascii_case(u)))
            });
            (arr.len() as u64, is_watching)
        }
        Some(w) => (
            w.as_u64().unwrap_or(0),
            rec.get("watching")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
        ),
        None => (0, false),
    };

    let forks = rec
        .get("forks")
        .or_else(|| rec.get("forks_count"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let patches_count = rec
        .get("patches_count")
        .and_then(|x| x.as_u64())
        .or_else(|| {
            rec.get("patches")
                .and_then(|p| p.as_array().map(|a| a.len() as u64))
        })
        .unwrap_or(0);
    let issues_count = rec
        .get("issues_count")
        .or_else(|| rec.get("open_issues_count"))
        .and_then(|x| x.as_u64())
        .or_else(|| {
            rec.get("issues")
                .and_then(|i| i.as_array().map(|a| a.len() as u64))
        })
        .unwrap_or(0);
    let mirrors: Vec<MirrorLink> = rec
        .get("mirrors")
        .or_else(|| rec.get("mirror_links"))
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().cloned().map(parse_mirror).collect())
        .unwrap_or_default();
    let mirrors_count = mirrors.len() as u32;
    let is_private = rec
        .get("private")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let rad = rec.get("radicle");
    let radicle_published = !is_private
        && rad
            .and_then(|r| r.get("published"))
            .and_then(|b| b.as_bool())
            .unwrap_or(false);
    let radicle_rid = if is_private {
        None
    } else {
        rad.and_then(|r| r.get("rid"))
            .or_else(|| rec.get("rid"))
            .and_then(|x| x.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned)
    };
    let radicle_delegates = s_arr(rad.and_then(|r| r.get("delegates")));
    let radicle_last_sync = rad
        .map(|r| ts_field(r, &["last_sync_at", "last_sync"]))
        .filter(|x| !x.is_empty());

    let ci_statuses = parse_ci_statuses(&v);
    let collaborators = parse_collaborators(rec);
    let branch_protections = parse_branch_protections(rec);
    let labels = parse_labels(rec);
    let milestones = parse_milestones(rec);
    let forked_from = rec
        .get("forked_from")
        .and_then(|x| x.as_str())
        .filter(|x| !x.is_empty())
        .map(str::to_owned);

    GitRepoSummary {
        uuid: s(rec, "uuid"),
        is_template: rec
            .get("is_template")
            .and_then(|b| b.as_bool())
            .unwrap_or_default(),
        is_root_repo,
        owner,
        name,
        full_name,
        description: s(rec, "description"),
        website: s(rec, "website"),
        default_branch: rec
            .get("default_branch")
            .and_then(|x| x.as_str())
            .filter(|x| !x.is_empty())
            .unwrap_or("main")
            .to_owned(),
        private: is_private,
        archived: rec
            .get("archived")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        topics: s_arr(rec.get("topics")),
        languages,
        branches: s_arr(rec.get("branches")),
        tags: s_arr(rec.get("tags")),
        stars,
        watchers,
        forks,
        patches_count,
        issues_count,
        releases_count: 0,
        starred,
        watching,
        mirrors_count,
        mirrors,
        radicle_published,
        radicle_rid,
        radicle_delegates,
        radicle_last_sync,
        ci_statuses,
        has_book: false,
        collaborators,
        branch_protections,
        labels,
        milestones,
        forked_from,
        updated_at: ts_field(rec, &["pushed_at", "created_at", "updated_at"]),
    }
}

fn parse_commit(v: serde_json::Value) -> GitCommitItem {
    let sha = {
        let a = s(&v, "sha");
        if a.is_empty() { s(&v, "oid") } else { a }
    };
    let full_msg = s(&v, "message");
    let subject = {
        let m = s(&v, "subject");
        if !m.is_empty() {
            m
        } else {
            full_msg.lines().next().unwrap_or("").to_owned()
        }
    };
    let author = {
        let a = s(&v, "author");
        if a.is_empty() {
            s(&v, "author_name")
        } else {
            a
        }
    };
    let date = ts_field(&v, &["date", "authored_at", "timestamp"]);
    GitCommitItem {
        short_sha: sha.chars().take(10).collect(),
        sha,
        branch: s(&v, "branch"),
        message: subject,
        body: full_msg,
        author,
        date,
        verified: v.get("verified").and_then(|b| b.as_bool()).unwrap_or(false),
        signature: None,
        files_changed: v.get("files_changed").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        additions: v.get("additions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        deletions: v.get("deletions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        files: Vec::new(),
        diff: v.get("diff").and_then(|x| x.as_str()).map(str::to_owned),
        parents: s_arr(v.get("parents")),
        change_id: v
            .get("change_id")
            .and_then(|x| x.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned),
        change_id_prefix_len: v
            .get("change_id_prefix_len")
            .and_then(|n| n.as_u64())
            .map(|n| n as usize),
        is_empty: v.get("is_empty").and_then(|b| b.as_bool()).unwrap_or(false),
        has_conflict: v
            .get("has_conflict")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        divergent: v
            .get("divergent")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        jj_conflicts: parse_jj_conflicts(v.get("jj_conflicts")),
    }
}

fn parse_graph_commit(v: serde_json::Value) -> GraphCommitItem {
    let sha = {
        let a = s(&v, "sha");
        if a.is_empty() { s(&v, "oid") } else { a }
    };
    let short_sha = {
        let ss = s(&v, "short_sha");
        if ss.is_empty() {
            sha.chars().take(10).collect()
        } else {
            ss
        }
    };
    let subject = {
        let m = s(&v, "subject");
        if !m.is_empty() {
            m
        } else {
            s(&v, "message").lines().next().unwrap_or("").to_owned()
        }
    };
    let refs: Vec<GraphRef> = v
        .get("refs")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|r| GraphRef {
                    name: s(r, "name"),
                    kind: s(r, "kind"),
                })
                .filter(|r| !r.name.is_empty())
                .collect()
        })
        .unwrap_or_default();
    GraphCommitItem {
        sha,
        short_sha,
        message: subject,
        author: {
            let a = s(&v, "author");
            if a.is_empty() {
                s(&v, "author_name")
            } else {
                a
            }
        },
        email: s(&v, "email"),
        date: ts_field(&v, &["date", "authored_at", "timestamp"]),
        parents: s_arr(v.get("parents")),
        refs,
        change_id: v
            .get("change_id")
            .and_then(|x| x.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned),
        change_id_prefix_len: v
            .get("change_id_prefix_len")
            .and_then(|n| n.as_u64())
            .map(|n| n as usize),
        is_empty: v.get("is_empty").and_then(|b| b.as_bool()).unwrap_or(false),
        has_conflict: v
            .get("has_conflict")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        divergent: v
            .get("divergent")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
    }
}

fn parse_interdiff_result(val: serde_json::Value) -> InterdiffResult {
    let files: Vec<PatchFileDiff> = val
        .get("files")
        .and_then(|a| a.as_array())
        .map(|arr| arr.iter().map(parse_file_diff).collect())
        .unwrap_or_default();
    let total_additions = val
        .get("total_additions")
        .and_then(|n| n.as_u64())
        .map(|n| n as usize)
        .unwrap_or_else(|| files.iter().map(|f| f.additions as usize).sum());
    let total_deletions = val
        .get("total_deletions")
        .and_then(|n| n.as_u64())
        .map(|n| n as usize)
        .unwrap_or_else(|| files.iter().map(|f| f.deletions as usize).sum());
    InterdiffResult {
        from_base_oid: s(&val, "from_base_oid"),
        from_head_oid: s(&val, "from_head_oid"),
        to_base_oid: s(&val, "to_base_oid"),
        to_head_oid: s(&val, "to_head_oid"),
        rebased_from_conflict: val
            .get("rebased_from_conflict")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        files,
        total_additions,
        total_deletions,
    }
}

fn parse_evolog_report(val: serde_json::Value) -> EvologReport {
    let entries = val
        .get("entries")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|e| {
                    let commit_oid = s_any(e, &["commit_oid", "oid", "sha"]);
                    let short_oid = {
                        let so = s(e, "short_oid");
                        if so.is_empty() {
                            commit_oid.chars().take(10).collect()
                        } else {
                            so
                        }
                    };
                    EvologEntry {
                        commit_oid,
                        short_oid,
                        change_id: s(e, "change_id"),
                        subject: s_any(e, &["subject", "message"]),
                        author: s_any(e, &["author", "author_name"]),
                        timestamp: ts_field(e, &["timestamp", "date", "authored_at"]),
                        operation_id: s(e, "operation_id"),
                        operation_description: s(e, "operation_description"),
                        is_empty: e.get("is_empty").and_then(|b| b.as_bool()).unwrap_or(false),
                        has_conflict: e
                            .get("has_conflict")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false),
                        visible: e.get("visible").and_then(|b| b.as_bool()).unwrap_or(false),
                        predecessors: s_arr(e.get("predecessors")),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    EvologReport {
        change_id: s(&val, "change_id"),
        divergent: val
            .get("divergent")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        visible_commits: s_arr(val.get("visible_commits")),
        entries,
    }
}

fn parse_jj_ops(val: serde_json::Value) -> Vec<JjOpEntry> {
    arr_from(Some(val), "ops")
        .into_iter()
        .map(|op| {
            let id = s(&op, "id");
            let short_id = {
                let sid = s(&op, "short_id");
                if sid.is_empty() {
                    id.chars().take(12).collect()
                } else {
                    sid
                }
            };
            let bookmarks = op
                .get("bookmarks")
                .and_then(|m| m.as_object())
                .map(|obj| {
                    obj.iter()
                        .filter_map(|(k, v)| v.as_str().map(|vs| (k.clone(), vs.to_owned())))
                        .collect()
                })
                .unwrap_or_default();
            JjOpEntry {
                id,
                short_id,
                parents: s_arr(op.get("parents")),
                description: s(&op, "description"),
                user: s(&op, "user"),
                hostname: s(&op, "hostname"),
                timestamp: ts_field(&op, &["timestamp", "date"]),
                bookmarks,
            }
        })
        .collect()
}

fn parse_jj_conflicts(val: Option<&serde_json::Value>) -> Vec<JjFileConflict> {
    let Some(v) = val else {
        return Vec::new();
    };
    let arr = v
        .as_array()
        .or_else(|| v.get("conflicts").and_then(|c| c.as_array()));
    let Some(items) = arr else {
        return Vec::new();
    };
    let parse_terms = |t: Option<&serde_json::Value>| -> Vec<JjConflictTerm> {
        t.and_then(|a| a.as_array())
            .map(|list| {
                list.iter()
                    .map(|item| JjConflictTerm {
                        label: s(item, "label"),
                        content: item
                            .get("content")
                            .and_then(|c| c.as_str())
                            .map(str::to_owned),
                        is_binary: item
                            .get("is_binary")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false),
                        absent: item
                            .get("absent")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    items
        .iter()
        .map(|c| JjFileConflict {
            path: s(c, "path"),
            bases: parse_terms(c.get("bases")),
            adds: parse_terms(c.get("adds")),
            conflict_markers: s(c, "conflict_markers"),
        })
        .collect()
}

fn parse_jj_undo_report(val: serde_json::Value) -> JjUndoReport {
    let parse_deltas = |key: &str| -> Vec<JjBookmarkDelta> {
        val.get(key)
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|d| JjBookmarkDelta {
                        name: s(d, "name"),
                        from_oid: opt_str_field(d, "from_oid"),
                        to_oid: opt_str_field(d, "to_oid"),
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    JjUndoReport {
        undone_op_id: s(&val, "undone_op_id"),
        restored_op_id: s(&val, "restored_op_id"),
        new_op_id: opt_str_field(&val, "new_op_id"),
        dry_run: val
            .get("dry_run")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        bookmark_changes: parse_deltas("bookmark_changes"),
        tag_changes: parse_deltas("tag_changes"),
    }
}

fn parse_stack_restack_report(val: serde_json::Value) -> StackRestackReport {
    serde_json::from_value(val.clone()).unwrap_or_else(|_| StackRestackReport {
        stack_id: s(&val, "stack_id"),
        restacked: Vec::new(),
        conflicts: s_arr(val.get("conflicts")),
    })
}

fn parse_stack_merge_report(val: serde_json::Value) -> StackMergeReport {
    serde_json::from_value(val.clone()).unwrap_or_else(|_| StackMergeReport {
        stack_id: s(&val, "stack_id"),
        merged: Vec::new(),
        stopped_at: opt_str_field(&val, "stopped_at"),
        reason: opt_str_field(&val, "reason"),
    })
}

fn parse_simple_toml_string_array(toml_src: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in toml_src.lines() {
        let trimmed = line.trim();
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        if lhs.trim() != key {
            continue;
        }
        let body = rhs.trim().trim_start_matches('[').trim_end_matches(']');
        for item in body.split(',') {
            let clean = item.trim().trim_matches('"').trim_matches('\'').trim();
            if !clean.is_empty() {
                out.push(clean.to_owned());
            }
        }
        break;
    }
    out
}

fn find_book_breadcrumbs(items: &[BookItem], target_slug: &str) -> Vec<String> {
    fn walk(items: &[BookItem], target: &str, acc: &mut Vec<String>) -> bool {
        for item in items {
            if item.slug == target && !target.is_empty() {
                acc.push(item.title.clone());
                return true;
            }
            if !item.children.is_empty() {
                acc.push(item.title.clone());
                if walk(&item.children, target, acc) {
                    return true;
                }
                acc.pop();
            }
        }
        false
    }
    let mut out = Vec::new();
    walk(items, target_slug, &mut out);
    out
}

fn parse_flake_info(flake_nix: Option<&str>, flake_lock: Option<&str>) -> FlakeInfo {
    let mut description = String::new();
    if let Some(nix_src) = flake_nix {
        for line in nix_src.lines().take(25) {
            let t = line.trim();
            let candidate = t.strip_prefix('{').map(str::trim).unwrap_or(t);
            if let Some(rest) = candidate.strip_prefix("description")
                && let Some((_, val)) = rest.split_once('=')
                && let Some(after_q) = val.trim_start().strip_prefix('"')
                && let Some((clean, _)) = after_q.split_once('"')
                && !clean.is_empty()
            {
                description = clean.to_owned();
                break;
            }
        }
    }
    let mut inputs: Vec<FlakeInputInfo> = Vec::new();
    if let Some(lock_src) = flake_lock
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(lock_src)
        && let Some(nodes) = val.get("nodes").and_then(|n| n.as_object())
    {
        let root_inputs = nodes
            .get("root")
            .and_then(|r| r.get("inputs"))
            .and_then(|i| i.as_object());
        if let Some(ri) = root_inputs {
            for (input_name, node_ref) in ri {
                let Some(node_key) = node_ref.as_str() else {
                    continue;
                };
                let Some(node) = nodes.get(node_key) else {
                    continue;
                };
                let locked = node.get("locked");
                let kind = locked
                    .and_then(|l| l.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("flake")
                    .to_owned();
                let source = if let Some(l) = locked {
                    if let (Some(o), Some(r)) = (
                        l.get("owner").and_then(|v| v.as_str()),
                        l.get("repo").and_then(|v| v.as_str()),
                    ) {
                        format!("{o}/{r}")
                    } else if let Some(u) = l.get("url").and_then(|v| v.as_str()) {
                        u.to_owned()
                    } else {
                        node_key.to_owned()
                    }
                } else {
                    node_key.to_owned()
                };
                let rev = locked
                    .and_then(|l| l.get("rev"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect();
                let last_modified = locked
                    .and_then(|l| l.get("lastModified"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                inputs.push(FlakeInputInfo {
                    name: input_name.clone(),
                    kind,
                    source,
                    rev,
                    last_modified,
                });
            }
        }
    }
    inputs.sort_by(|a, b| a.name.cmp(&b.name));
    FlakeInfo {
        has_flake_nix: flake_nix.is_some(),
        has_flake_lock: flake_lock.is_some(),
        description,
        inputs,
    }
}

fn parse_ci_statuses(v: &serde_json::Value) -> Vec<CiCheck> {
    let rec = v.get("repo").unwrap_or(v);
    let raw = v
        .get("latest_ci_statuses")
        .or_else(|| v.get("ci_statuses"))
        .or_else(|| rec.get("ci_statuses"))
        .or_else(|| v.get("checks"));
    raw.and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| CiCheck {
                    commit: s(c, "commit"),
                    context: {
                        let ctx = s(c, "context");
                        if ctx.is_empty() { s(c, "name") } else { ctx }
                    },
                    state: s(c, "state"),
                    target_url: c
                        .get("target_url")
                        .and_then(|x| x.as_str())
                        .filter(|x| !x.is_empty())
                        .map(str::to_owned),
                    description: s(c, "description"),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_collaborators(rec: &serde_json::Value) -> Vec<RepoCollaborator> {
    rec.get("collaborators")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let username = s(c, "username");
                    if username.is_empty() {
                        return None;
                    }
                    let perm = {
                        let p = s(c, "permission");
                        if p.is_empty() { "write".to_owned() } else { p }
                    };
                    Some(RepoCollaborator {
                        username,
                        permission: perm,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn require_repo_path(repo: &str) -> BffResult<()> {
    if !validate_namespace_path(repo) {
        return Err(BffError::bad_request("invalid repository path"));
    }
    Ok(())
}

fn make_multipart_boundary(payload: &[u8]) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    loop {
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let boundary = format!("----HaloVecoAssetBoundary{nanos:x}-{n:x}");
        if !payload
            .windows(boundary.len())
            .any(|w| w == boundary.as_bytes())
        {
            return boundary;
        }
    }
}

fn format_attachment_disposition(filename: &str, inline: bool) -> String {
    let disp = if inline { "inline" } else { "attachment" };
    let mut ascii = String::with_capacity(filename.len());
    let mut needs_ext = false;
    for ch in filename.chars() {
        if ch.is_ascii() && !ch.is_ascii_control() && !matches!(ch, '"' | '\\' | ';') {
            ascii.push(ch);
        } else {
            ascii.push('_');
            needs_ext = true;
        }
    }
    let fallback = if ascii.trim().is_empty() {
        needs_ext = true;
        "attachment".to_owned()
    } else {
        ascii
    };
    if needs_ext {
        format!(
            "{disp}; filename=\"{fallback}\"; filename*=UTF-8''{}",
            encode_segment(filename)
        )
    } else {
        format!("{disp}; filename=\"{fallback}\"")
    }
}

fn validate_attachment_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !matches!(id, "." | "..")
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn validate_attachment_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !matches!(name, "." | "..")
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(|c| c.is_control())
}

fn parse_wiki_history(fallback_slug: &str, val: serde_json::Value) -> WikiHistoryResponse {
    let slug = {
        let s_val = s(&val, "slug");
        if s_val.is_empty() {
            fallback_slug.to_owned()
        } else {
            s_val
        }
    };
    let commits = arr_from(Some(val.clone()), "commits")
        .into_iter()
        .map(|c| {
            let oid = s_any(&c, &["oid", "sha"]);
            let short_oid = {
                let sh = s_any(&c, &["short_oid", "short_sha"]);
                if sh.is_empty() {
                    oid.chars().take(7).collect()
                } else {
                    sh
                }
            };
            WikiHistoryCommit {
                oid,
                short_oid,
                subject: s_any(&c, &["subject", "message", "summary"]),
                author_name: s_any(&c, &["author_name", "author"]),
                authored_at: ts_field(&c, &["authored_at", "date", "timestamp"]),
            }
        })
        .collect();
    let diff = val
        .get("diff")
        .filter(|d| d.is_object())
        .map(|d| WikiRevisionDiff {
            oid: s_any(d, &["oid", "sha"]),
            subject: s_any(d, &["subject", "message"]),
            files: d
                .get("files")
                .and_then(|a| a.as_array())
                .map(|arr| arr.iter().map(parse_file_diff).collect())
                .unwrap_or_default(),
        });
    WikiHistoryResponse {
        slug,
        commits,
        diff,
    }
}

fn rewrite_veco_release_asset_url(repo: &str, tag: &str, name: &str, raw_url: &str) -> String {
    let path_part = raw_url.split(['?', '#']).next().unwrap_or(raw_url);
    let rel_path = if let Some((_, rest)) = path_part.split_once("://") {
        rest.find('/').map(|idx| &rest[idx..]).unwrap_or("")
    } else {
        path_part
    };
    let canonical = repo.trim().trim_matches('/');
    let prefix = format!("/api/v1/repos/{canonical}/releases/");
    if let Some(after_prefix) = rel_path.strip_prefix(&prefix)
        && let Some((rel_seg, asset_seg)) = after_prefix.split_once("/assets/")
        && !rel_seg.is_empty()
        && !rel_seg.contains('/')
        && !asset_seg.is_empty()
        && !asset_seg.contains('/')
    {
        let target_tag = if tag.is_empty() { rel_seg } else { tag };
        let decoded_asset = decode_percent(asset_seg);
        let target_name = if name.is_empty() {
            decoded_asset.as_str()
        } else {
            name
        };
        return format!(
            "/bff/v1/veco/repo/{}/releases/{}/assets/{}",
            encode_repo_id(canonical),
            encode_segment(target_tag),
            encode_segment(target_name),
        );
    }
    raw_url.to_owned()
}

fn rewrite_release_link(repo: &str, tag: &str, mut link: ReleaseLink) -> ReleaseLink {
    let effective_tag = if tag.is_empty() {
        link.tag.as_str()
    } else {
        tag
    };
    link.url = rewrite_veco_release_asset_url(repo, effective_tag, &link.name, &link.url);
    link
}

fn build_tracker_search_path(base: &str, opts: &TrackerSearchOptions) -> String {
    let mut params = Vec::new();
    let q = opts.query.trim();
    if !q.is_empty() {
        params.push(format!("q={}", encode_segment(q)));
    }
    for (k, v) in [
        ("repo", opts.repo.as_deref()),
        ("state", opts.state.as_deref()),
        ("author", opts.author.as_deref()),
        ("assignee", opts.assignee.as_deref()),
        ("reviewer", opts.reviewer.as_deref()),
        ("label", opts.label.as_deref()),
        ("milestone", opts.milestone.as_deref()),
    ] {
        if let Some(val) = v.map(str::trim).filter(|x| !x.is_empty()) {
            params.push(format!("{k}={}", encode_segment(val)));
        }
    }
    if let Some(lim) = opts.limit {
        params.push(format!("limit={}", lim.clamp(1, 500)));
    }
    if params.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{}", params.join("&"))
    }
}

fn opt_str_field(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
}

fn parse_reactions(v: &serde_json::Value) -> BTreeMap<String, Vec<String>> {
    v.get("reactions")
        .and_then(|m| m.as_object())
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, users)| {
                    let list = s_arr(Some(users));
                    (!list.is_empty()).then_some((k.clone(), list))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_lfs_locks(val: serde_json::Value) -> Vec<LfsLockInfo> {
    let items = if val.is_array() {
        val.as_array().cloned().unwrap_or_default()
    } else {
        arr_from(Some(val), "locks")
    };
    items
        .into_iter()
        .filter_map(|item| {
            let path = s(&item, "path");
            if path.is_empty() {
                return None;
            }
            let owner = item
                .get("owner")
                .and_then(|o| {
                    o.get("name")
                        .and_then(|n| n.as_str())
                        .or_else(|| o.as_str())
                })
                .unwrap_or_default()
                .to_owned();
            Some(LfsLockInfo {
                id: s(&item, "id"),
                path,
                locked_at: ts_field(&item, &["locked_at", "created_at"]),
                owner,
            })
        })
        .collect()
}

fn parse_issue_item(i: &serde_json::Value) -> GitIssue {
    let body = {
        let b = s(i, "body");
        if b.is_empty() { s(i, "description") } else { b }
    };
    let comments = i
        .get("comments")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    let cb = s(c, "body");
                    IssueComment {
                        id: s(c, "id"),
                        author: s(c, "author"),
                        body_html: Some(render_markdown_safe(&cb)),
                        body: cb,
                        created_at: s(c, "created_at"),
                        edited_at: opt_str_field(c, "edited_at"),
                        reactions: parse_reactions(c),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    GitIssue {
        id: s(i, "id"),
        number: i.get("number").and_then(|n| n.as_u64()).unwrap_or(0),
        title: s(i, "title"),
        body_html: Some(render_markdown_safe(&body)),
        body,
        state: s(i, "state"),
        author: s(i, "author"),
        labels: s_arr(i.get("labels")),
        assignees: s_arr(i.get("assignees")),
        milestone: opt_str_field(i, "milestone"),
        close_reason: opt_str_field(i, "close_reason"),
        pinned: i.get("pinned").and_then(|b| b.as_bool()).unwrap_or(false),
        locked: i.get("locked").and_then(|b| b.as_bool()).unwrap_or(false),
        comments,
        reactions: parse_reactions(i),
        created_at: s(i, "created_at"),
        updated_at: s(i, "updated_at"),
    }
}

fn parse_patch_item(p: &serde_json::Value, repo_checks: &[CiCheck]) -> GitPatch {
    let raw_state = s(p, "state");
    let state = match raw_state.as_str() {
        "merged" => "merged".to_owned(),
        "archived" | "closed" => "closed".to_owned(),
        "draft" => "draft".to_owned(),
        _ => "open".to_owned(),
    };
    let is_draft = state == "draft" || p.get("draft").and_then(|b| b.as_bool()).unwrap_or(false);
    let body = {
        let b = s(p, "body");
        if b.is_empty() { s(p, "description") } else { b }
    };
    let mut reviews: Vec<PatchReview> = p
        .get("reviews")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|r| {
                    let raw_v = s(r, "verdict");
                    let verdict = match raw_v.as_str() {
                        "accept" | "approved" => "approved".to_owned(),
                        "reject" | "changes_requested" => "changes_requested".to_owned(),
                        _ => "comment".to_owned(),
                    };
                    let rb = {
                        let b = s(r, "body");
                        if b.is_empty() { s(r, "summary") } else { b }
                    };
                    PatchReview {
                        id: s(r, "id"),
                        author: {
                            let a = s(r, "author");
                            if a.is_empty() { s(r, "reviewer") } else { a }
                        },
                        verdict,
                        body_html: Some(render_markdown_safe(&rb)),
                        body: rb,
                        path: None,
                        line: None,
                        side: None,
                        reply_to: opt_str_field(r, "reply_to"),
                        created_at: ts_field(r, &["created_at", "timestamp"]),
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let mut comments: Vec<IssueComment> = Vec::new();
    if let Some(arr) = p.get("comments").and_then(|a| a.as_array()) {
        for c in arr {
            let cb = s(c, "body");
            let reply_to = opt_str_field(c, "reply_to");
            if let Some(loc) = c.get("location").and_then(|l| l.as_object()) {
                let fp = loc
                    .get("file_path")
                    .or_else(|| loc.get("path"))
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                let ln = loc.get("line").and_then(|v| v.as_u64()).map(|n| n as u32);
                let side = loc
                    .get("side")
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned);
                reviews.push(PatchReview {
                    id: s(c, "id"),
                    author: s(c, "author"),
                    verdict: "comment".to_owned(),
                    body_html: Some(render_markdown_safe(&cb)),
                    body: cb,
                    path: fp,
                    line: ln,
                    side,
                    reply_to,
                    created_at: ts_field(c, &["created_at", "timestamp"]),
                });
            } else {
                comments.push(IssueComment {
                    id: s(c, "id"),
                    author: s(c, "author"),
                    body_html: Some(render_markdown_safe(&cb)),
                    body: cb,
                    created_at: ts_field(c, &["created_at", "timestamp"]),
                    edited_at: opt_str_field(c, "edited_at"),
                    reactions: parse_reactions(c),
                });
            }
        }
    }

    let revisions: Vec<PatchRevision> = p
        .get("revisions")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .enumerate()
                .map(|(idx, rev)| PatchRevision {
                    id: {
                        let id = s(rev, "id");
                        if id.is_empty() {
                            format!("rev-{}", idx + 1)
                        } else {
                            id
                        }
                    },
                    index: idx + 1,
                    base: s_any(rev, &["base_oid", "base"]),
                    oid: s_any(rev, &["head_oid", "oid", "head"]),
                    description: s(rev, "description"),
                    timestamp: ts_field(rev, &["timestamp", "created_at"]),
                })
                .collect()
        })
        .unwrap_or_default();

    let mut checks = parse_ci_statuses(p);
    if checks.is_empty() {
        checks = repo_checks.to_vec();
    }

    GitPatch {
        id: s(p, "id"),
        number: p.get("number").and_then(|n| n.as_u64()).unwrap_or(0),
        title: s(p, "title"),
        body_html: Some(render_markdown_safe(&body)),
        body,
        mergeable: p
            .get("mergeable")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        conflicts: s_arr(p.get("conflicts")),
        revisions,
        state,
        is_draft,
        author: s(p, "author"),
        head_branch: s(p, "head_branch"),
        base_branch: s(p, "base_branch"),
        head_repo_uuid: opt_str_field(p, "head_repo_uuid"),
        head_repo_path: opt_str_field(p, "head_repo_path"),
        labels: s_arr(p.get("labels")),
        milestone: opt_str_field(p, "milestone"),
        locked: p.get("locked").and_then(|b| b.as_bool()).unwrap_or(false),
        reviews,
        comments,
        reactions: parse_reactions(p),
        checks,
        files: p
            .get("files")
            .and_then(|a| a.as_array())
            .map(|arr| arr.iter().map(parse_file_diff).collect())
            .unwrap_or_default(),
        created_at: ts_field(p, &["created_at", "timestamp"]),
        updated_at: ts_field(p, &["updated_at", "created_at", "timestamp"]),
        change_id: opt_str_field(p, "change_id"),
        stack_id: opt_str_field(p, "stack_id"),
        stack_parent_change_id: opt_str_field(p, "stack_parent_change_id"),
        divergent: p
            .get("divergent")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
    }
}

fn parse_cast_run(run: serde_json::Value) -> CastRunSummary {
    let commit = {
        let c = s(&run, "commit_oid");
        if c.is_empty() { s(&run, "commit") } else { c }
    };
    let ref_name = {
        let r = s(&run, "branch");
        if r.is_empty() { s(&run, "ref_name") } else { r }
    };
    CastRunSummary {
        id: s(&run, "id"),
        status: s(&run, "status"),
        commit,
        ref_name,
        started_at: ts_field(&run, &["started_at", "created_at"]),
        duration_secs: run
            .get("duration_secs")
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
        url: s(&run, "url"),
    }
}

fn parse_branch_protections(rec: &serde_json::Value) -> Vec<BranchProtection> {
    rec.get("branch_protections")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|b| BranchProtection {
                    id: s(b, "id"),
                    branch_pattern: {
                        let p = s(b, "branch_pattern");
                        if p.is_empty() { s(b, "pattern") } else { p }
                    },
                    block_force_push: b
                        .get("block_force_push")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(true),
                    require_approvals: b
                        .get("require_approvals")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0) as u32,
                    require_ci: b
                        .get("require_ci")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false),
                    require_signed_commits: b
                        .get("require_signed_commits")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false),
                    require_codeowners: b
                        .get("require_codeowners")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_labels(rec: &serde_json::Value) -> Vec<RepoLabel> {
    rec.get("labels")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|l| {
                    let name = s(l, "name");
                    if name.is_empty() {
                        return None;
                    }
                    Some(RepoLabel {
                        name,
                        color: {
                            let c = s(l, "color");
                            if c.is_empty() {
                                "#6b7280".to_owned()
                            } else {
                                c
                            }
                        },
                        description: s(l, "description"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_milestones(rec: &serde_json::Value) -> Vec<RepoMilestone> {
    rec.get("milestones")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let title = s(m, "title");
                    if title.is_empty() {
                        return None;
                    }
                    Some(RepoMilestone {
                        title,
                        state: {
                            let st = s(m, "state");
                            if st.is_empty() { "open".to_owned() } else { st }
                        },
                        due_on: m
                            .get("due_on")
                            .and_then(|x| x.as_str())
                            .filter(|x| !x.is_empty())
                            .map(str::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn root_owner_of(ns: &str) -> &str {
    let trimmed = ns.trim_matches('/');
    trimmed.split('/').next().unwrap_or(trimmed)
}

fn derive_folder_chain(full_path: &str) -> Vec<GitFolder> {
    let segs: Vec<&str> = full_path
        .split('/')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .collect();
    if segs.len() < 2 {
        return Vec::new();
    }
    let root = segs[0].to_owned();
    let mut out = Vec::with_capacity(segs.len() - 1);
    for i in 1..segs.len() {
        let rel = segs[1..=i].join("/");
        let fp = format!("{root}/{rel}");
        out.push(GitFolder {
            root: root.clone(),
            path: rel,
            full_path: fp,
            has_repo: false,
        });
    }
    out
}

fn can_read_repo(
    caller: &Identity,
    is_admin: bool,
    repo: &GitRepoSummary,
    orgs: &[GitOrgSummary],
) -> bool {
    if !repo.private || is_admin {
        return true;
    }
    let Some(user) = caller.user.as_deref() else {
        return false;
    };
    let root = if repo.owner.trim().is_empty() {
        root_owner_of(&repo.full_name)
    } else {
        root_owner_of(&repo.owner)
    };
    if root.eq_ignore_ascii_case(user) {
        return true;
    }
    if repo
        .collaborators
        .iter()
        .any(|c| c.username.eq_ignore_ascii_case(user))
    {
        return true;
    }
    orgs.iter().any(|o| {
        o.name.eq_ignore_ascii_case(root) && o.members.iter().any(|m| m.eq_ignore_ascii_case(user))
    })
}

fn parse_known_hosts_file(path: &std::path::Path) -> Vec<KnownHostEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let raw_host = parts[0].split(',').next().unwrap_or(parts[0]);
        let host = raw_host
            .strip_prefix('[')
            .and_then(|s| s.split_once("]:").map(|(h, _)| h))
            .unwrap_or(raw_host)
            .to_owned();
        let key_type = parts[1].to_owned();
        let key_body = parts[2];
        let fingerprint = if key_body.starts_with("SHA256:") || key_body.starts_with("MD5:") {
            key_body.to_owned()
        } else {
            let short: String = key_body.chars().take(32).collect();
            format!("key:{short}")
        };
        out.push(KnownHostEntry {
            host,
            key_type,
            fingerprint,
            pinned: true,
        });
    }
    out
}

fn derive_mirror_name(url: &str, existing: &[MirrorLink]) -> String {
    let used: HashSet<&str> = existing.iter().map(|m| m.name.as_str()).collect();
    let host = if let Some(after_at) = url.split_once('@').map(|(_, r)| r) {
        after_at
            .split([':', '/'])
            .next()
            .unwrap_or("remote")
            .to_ascii_lowercase()
    } else if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("ssh://"))
        .or_else(|| url.strip_prefix("git://"))
    {
        rest.split(['/', ':'])
            .next()
            .unwrap_or("remote")
            .to_ascii_lowercase()
    } else {
        "remote".to_owned()
    };
    let base = if host.contains("github.com") {
        "github".to_owned()
    } else if host.contains("codeberg.org") {
        "codeberg".to_owned()
    } else if host.contains("gitlab.com") {
        "gitlab".to_owned()
    } else {
        let cleaned: String = host
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let trimmed = cleaned.trim_matches('-');
        if trimmed.is_empty() {
            "mirror".to_owned()
        } else {
            trimmed.to_owned()
        }
    };
    let mut name = base.clone();
    let mut idx = 2u32;
    while used.contains(name.as_str()) {
        name = format!("{base}-{idx}");
        idx += 1;
    }
    name
}

fn join_posix(base: &str, rel: &str) -> String {
    let clean_rel = rel.trim_start_matches("./").trim_start_matches('/');
    let clean_base = base.trim_end_matches('/');
    if clean_base.is_empty() || clean_base == "." {
        clean_rel.to_owned()
    } else {
        format!("{clean_base}/{clean_rel}")
    }
}

fn parse_simple_toml_string(toml: &str, key: &str) -> Option<String> {
    for raw in toml.lines() {
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, rest)) = line.split_once('=') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        let val = rest.trim();
        if let Some(inner) = val.strip_prefix('"')
            && let Some(end) = inner.find('"')
        {
            return Some(inner[..end].to_owned());
        }
    }
    None
}

fn parse_summary_md(summary: &str, src_dir: &str) -> Vec<BookItem> {
    let mut roots: Vec<BookItem> = Vec::new();
    let mut stack: Vec<(usize, BookItem)> = Vec::new();

    let flush_stack =
        |stack: &mut Vec<(usize, BookItem)>, roots: &mut Vec<BookItem>, min_indent: usize| {
            while let Some((top_indent, _)) = stack.last() {
                if *top_indent < min_indent {
                    break;
                }
                if let Some((_, done)) = stack.pop() {
                    if let Some((_, parent)) = stack.last_mut() {
                        parent.children.push(done);
                    } else {
                        roots.push(done);
                    }
                }
            }
        };

    for raw_line in summary.replace("\r\n", "\n").lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(title) = trimmed.strip_prefix("# ") {
            let t = title.trim();
            if roots.is_empty() && stack.is_empty() && t.eq_ignore_ascii_case("summary") {
                continue;
            }
            flush_stack(&mut stack, &mut roots, 0);
            roots.push(BookItem {
                kind: "part".to_owned(),
                title: t.to_owned(),
                path: String::new(),
                slug: String::new(),
                children: Vec::new(),
            });
            continue;
        }
        if (trimmed.len() >= 3 && trimmed.chars().all(|c| c == '-'))
            || (trimmed.len() >= 3 && trimmed.chars().all(|c| c == '*'))
            || (trimmed.len() >= 3 && trimmed.chars().all(|c| c == '_'))
        {
            flush_stack(&mut stack, &mut roots, 0);
            roots.push(BookItem {
                kind: "divider".to_owned(),
                title: String::new(),
                path: String::new(),
                slug: String::new(),
                children: Vec::new(),
            });
            continue;
        }

        let mut indent = 0usize;
        let mut rest_idx = 0usize;
        for (idx, ch) in raw_line.char_indices() {
            match ch {
                ' ' => indent += 1,
                '\t' => indent += 2,
                _ => {
                    rest_idx = idx;
                    break;
                }
            }
        }
        let rest = &raw_line[rest_idx..];
        let after_bullet =
            if let Some(b) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")) {
                b.trim_start()
            } else if indent == 0 && rest.starts_with('[') && rest.contains("](") {
                // Unbulleted mdBook prefix/suffix chapter (e.g. `[Introduction](introduction.md)`).
                rest
            } else {
                continue;
            };
        let Some(after_lb) = after_bullet.strip_prefix('[') else {
            continue;
        };
        let Some((title, after_rb)) = after_lb.split_once("](") else {
            continue;
        };
        let Some((raw_href, _)) = after_rb.split_once(')') else {
            continue;
        };
        let title = title.trim().to_owned();
        let href = raw_href.trim();
        let item = if href.is_empty() {
            BookItem {
                kind: "draft".to_owned(),
                title,
                path: String::new(),
                slug: String::new(),
                children: Vec::new(),
            }
        } else {
            let clean = href.trim_start_matches("./");
            let slug = clean
                .strip_suffix(".md")
                .or_else(|| clean.strip_suffix(".MD"))
                .unwrap_or(clean)
                .to_owned();
            BookItem {
                kind: "chapter".to_owned(),
                title,
                path: join_posix(src_dir, clean),
                slug,
                children: Vec::new(),
            }
        };
        flush_stack(&mut stack, &mut roots, indent);
        stack.push((indent, item));
    }
    flush_stack(&mut stack, &mut roots, 0);
    roots
}

fn flatten_book_items(items: &[BookItem], depth: usize, out: &mut Vec<BookFlatEntry>) {
    for item in items {
        if !item.path.is_empty()
            && !item.slug.is_empty()
            && (item.kind.is_empty() || item.kind == "chapter")
        {
            out.push(BookFlatEntry {
                title: item.title.clone(),
                path: item.path.clone(),
                slug: item.slug.clone(),
                depth,
            });
        }
        if !item.children.is_empty() {
            flatten_book_items(&item.children, depth + 1, out);
        }
    }
}

fn split_unified_diff(diff: &str) -> Vec<PatchFileDiff> {
    let mut files: Vec<PatchFileDiff> = Vec::new();
    let mut cur_path = String::new();
    let mut cur_status = "modified".to_owned();
    let mut cur_buf = String::new();
    let mut cur_add = 0u32;
    let mut cur_del = 0u32;

    let flush = |files: &mut Vec<PatchFileDiff>,
                 cur_path: &mut String,
                 cur_status: &mut String,
                 cur_buf: &mut String,
                 cur_add: &mut u32,
                 cur_del: &mut u32| {
        if !cur_path.is_empty() {
            files.push(PatchFileDiff {
                path: std::mem::take(cur_path),
                status: std::mem::replace(cur_status, "modified".to_owned()),
                additions: *cur_add,
                deletions: *cur_del,
                patch: std::mem::take(cur_buf),
            });
            *cur_add = 0;
            *cur_del = 0;
        }
    };

    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush(
                &mut files,
                &mut cur_path,
                &mut cur_status,
                &mut cur_buf,
                &mut cur_add,
                &mut cur_del,
            );
            let b_part = rest.split_whitespace().nth(1).unwrap_or("file");
            cur_path = b_part.strip_prefix("b/").unwrap_or(b_part).to_owned();
            cur_buf.push_str(line);
            cur_buf.push('\n');
            continue;
        }
        if cur_path.is_empty() {
            continue;
        }
        if line.starts_with("new file mode") {
            cur_status = "added".to_owned();
        } else if line.starts_with("deleted file mode") {
            cur_status = "deleted".to_owned();
        } else if line.starts_with("rename to ") {
            cur_status = "renamed".to_owned();
        } else if line.starts_with('+') && !line.starts_with("+++") {
            cur_add += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            cur_del += 1;
        }
        cur_buf.push_str(line);
        cur_buf.push('\n');
    }
    flush(
        &mut files,
        &mut cur_path,
        &mut cur_status,
        &mut cur_buf,
        &mut cur_add,
        &mut cur_del,
    );
    files
}

fn content_type_for_path(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "apng" => "image/apng",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" | "ogg" => "video/ogg",
        "mov" => "video/quicktime",
        "pdf" => "application/pdf",
        "json" => "application/json; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "text/plain; charset=utf-8",
    }
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_diff_uses_veco_compare_fields() {
        let result = parse_compare_result(
            "",
            "",
            serde_json::json!({"base_oid":"old","head_oid":"new","ahead_commits":[{"oid":"new","subject":"Update greeting"}]}),
        );
        assert_eq!(result.base, "old");
        assert_eq!(result.head, "new");
        assert_eq!(result.commits[0].sha, "new");
    }

    #[test]
    fn derives_nested_folder_chains() {
        let chain = derive_folder_chain("org/team/sub");
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].root, "org");
        assert_eq!(chain[0].path, "team");
        assert_eq!(chain[0].full_path, "org/team");
        assert_eq!(chain[1].root, "org");
        assert_eq!(chain[1].path, "team/sub");
        assert_eq!(chain[1].full_path, "org/team/sub");
        assert!(derive_folder_chain("single").is_empty());
    }

    #[test]
    fn derives_unique_mirror_names() {
        let mut existing = Vec::new();
        let n1 = derive_mirror_name("git@github.com:org/repo.git", &existing);
        assert_eq!(n1, "github");
        existing.push(MirrorLink {
            name: n1,
            ..Default::default()
        });
        let n2 = derive_mirror_name("https://github.com/org/other.git", &existing);
        assert_eq!(n2, "github-2");
        assert_eq!(
            derive_mirror_name("https://codeberg.org/user/repo.git", &existing),
            "codeberg"
        );
    }

    #[test]
    fn parses_mdbook_summary_tree() {
        let md = r#"
# Summary

- [Intro](intro.md)
# Part One
- [Guide](guide/index.md)
  - [Install](guide/install.md)
- [Draft]()
---
- [Appendix](appendix.md)
"#;
        let items = parse_summary_md(md, "book/src");
        let mut flat = Vec::new();
        flatten_book_items(&items, 0, &mut flat);
        assert_eq!(flat.len(), 4);
        assert_eq!(flat[0].slug, "intro");
        assert_eq!(flat[0].path, "book/src/intro.md");
        assert_eq!(flat[1].slug, "guide/index");
        assert_eq!(flat[2].slug, "guide/install");
        assert_eq!(flat[2].depth, 1);
        assert_eq!(flat[3].slug, "appendix");
    }

    #[test]
    fn enforces_private_repo_rbac() {
        let repo = GitRepoSummary {
            owner: "acme/platform".to_owned(),
            name: "secret".to_owned(),
            full_name: "acme/platform/secret".to_owned(),
            private: true,
            ..Default::default()
        };
        let orgs = vec![GitOrgSummary {
            name: "acme".to_owned(),
            members: vec!["alice".to_owned()],
            ..Default::default()
        }];
        let anon = Identity::default();
        assert!(!can_read_repo(&anon, false, &repo, &orgs));
        let outsider = Identity {
            user: Some("bob".to_owned()),
            ..Default::default()
        };
        assert!(!can_read_repo(&outsider, false, &repo, &orgs));
        let member = Identity {
            user: Some("alice".to_owned()),
            ..Default::default()
        };
        assert!(can_read_repo(&member, false, &repo, &orgs));
        assert!(can_read_repo(&outsider, true, &repo, &orgs));

        let root_summary = parse_repo_summary(
            serde_json::json!({
                "path": "acme",
                "private": true,
                "default_branch": "main",
            }),
            Some("alice"),
        );
        assert!(root_summary.is_root_repo);
        assert_eq!(root_summary.full_name, "acme");
        assert_eq!(root_summary.name, "acme");
        assert!(!can_read_repo(&outsider, false, &root_summary, &orgs));
        assert!(can_read_repo(&member, false, &root_summary, &orgs));
    }

    #[test]
    fn markdown_highlights_fenced_code_blocks() {
        let html = render_markdown_safe("```rust\nfn main() { let x = 42; }\n```");
        assert!(html.contains("hl-kw"));
        assert!(html.contains("hl-num"));
        assert!(html.contains("md-code-wrap"));
    }

    #[test]
    fn parses_commit_detail_wrapped_payload_and_signature() {
        let payload = serde_json::json!({
            "commit": {
                "oid": "abcdef1234567890abcdef1234567890abcdef12",
                "message": "feat: add acl editor\n\nDetailed body",
                "author": "bresilla",
                "timestamp": 1735689600
            },
            "files": [
                {
                    "path": "src/main.rs",
                    "status": "modified",
                    "additions": 12,
                    "deletions": 3,
                    "patch": "@@ -1,3 +1,5 @@\n-old\n+new"
                }
            ],
            "total_additions": 12,
            "total_deletions": 3,
            "signature": {
                "verified": true,
                "kind": "ssh",
                "fingerprint": "SHA256:abc123",
                "signer": "bresilla"
            }
        });
        let detail = parse_commit_detail(payload);
        assert_eq!(detail.sha, "abcdef1234567890abcdef1234567890abcdef12");
        assert_eq!(detail.message, "feat: add acl editor");
        assert_eq!(detail.files_changed, 1);
        assert_eq!(detail.additions, 12);
        assert_eq!(detail.deletions, 3);
        assert!(detail.verified);
        let sig = detail.signature.expect("signature should be present");
        assert_eq!(sig.fingerprint, "SHA256:abc123");
        assert_eq!(sig.kind, "ssh");
        assert!(
            detail
                .diff
                .unwrap()
                .contains("diff --git a/src/main.rs b/src/main.rs")
        );
    }

    #[test]
    fn parses_blame_commit_oid_and_timestamp() {
        let payload = serde_json::json!({
            "lines": [
                {
                    "line_no": 1,
                    "commit_oid": "1122334455667788",
                    "author": "alice",
                    "timestamp": 1735689600,
                    "content": "fn main() {}"
                },
                {
                    "line": 2,
                    "sha": "9988776655443322",
                    "author_name": "bob",
                    "date": "2026-01-02T03:04:05Z",
                    "text": "}"
                }
            ]
        });
        let lines = parse_blame_lines(payload);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].sha, "1122334455667788");
        assert_eq!(lines[0].author, "alice");
        assert_eq!(lines[0].date, "2025-01-01T00:00:00Z");
        assert_eq!(lines[1].sha, "9988776655443322");
        assert_eq!(lines[1].date, "2026-01-02T03:04:05Z");
    }

    #[test]
    fn parses_search_hits_location_and_commit_fallback() {
        let payload = serde_json::json!({
            "hits": [
                {
                    "repo": "bresilla/halo",
                    "location": "plugins/veco/src/bff.rs",
                    "line_no": 42,
                    "snippet": "fn parse_search_hits",
                    "kind": "code"
                },
                {
                    "repo": "bresilla/halo",
                    "path": "README.md",
                    "line": 7,
                    "snippet": "legacy path fallback"
                }
            ]
        });
        let hits = parse_search_hits(payload);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].path, "plugins/veco/src/bff.rs");
        assert_eq!(hits[0].line_no, 42);
        assert_eq!(hits[1].path, "README.md");
        assert_eq!(hits[1].line_no, 7);
    }

    #[test]
    fn parses_acl_audit_timestamp_principal_path() {
        let payload = serde_json::json!({
            "entries": [
                {
                    "timestamp": "2026-04-01T10:00:00Z",
                    "principal": "user:alice",
                    "action": "push",
                    "path": "bresilla/halo",
                    "allowed": false,
                    "reason": "branch protected"
                },
                {
                    "at": "2026-04-01T09:00:00Z",
                    "actor": "bob",
                    "action": "read",
                    "resource": "bresilla/public",
                    "allowed": true
                }
            ]
        });
        let entries = parse_acl_audit(payload);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].at, "2026-04-01T10:00:00Z");
        assert_eq!(entries[0].actor, "user:alice");
        assert_eq!(entries[0].resource, "bresilla/halo");
        assert!(!entries[0].allowed);
        assert_eq!(entries[1].actor, "bob");
        assert_eq!(entries[1].resource, "bresilla/public");
        assert!(entries[1].allowed);
    }

    #[test]
    fn parses_trash_original_path() {
        let payload = serde_json::json!({
            "trash": [
                {
                    "id": "tr-1",
                    "original_path": "bresilla/old-repo",
                    "deleted_at": "2026-03-01T12:00:00Z",
                    "deleted_by": "bresilla"
                },
                {
                    "id": "tr-2",
                    "full_name": "acme/legacy",
                    "deleted_at": "2026-03-02T12:00:00Z"
                }
            ]
        });
        let items = parse_trash_entries(Some(payload));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].full_name, "bresilla/old-repo");
        assert_eq!(items[1].full_name, "acme/legacy");
    }

    #[test]
    fn enforces_private_repo_radicle_hard_guard() {
        assert!(ensure_radicle_publish_allowed(true).is_err());
        assert!(ensure_radicle_publish_allowed(false).is_ok());

        let summary_json = serde_json::json!({
            "repo": {
                "path": "bresilla/secret",
                "private": true,
                "radicle": {
                    "published": true,
                    "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGgWv5"
                }
            }
        });
        let summary = parse_repo_summary(summary_json.clone(), Some("bresilla"));
        assert!(summary.private);
        assert!(!summary.radicle_published);
        assert!(summary.radicle_rid.is_none());

        let rad_state = parse_radicle_repo_state(&summary_json, None, &serde_json::json!({}));
        assert!(rad_state.private);
        assert!(!rad_state.published);
        assert!(rad_state.rid.is_none());

        let node_json = serde_json::json!({
            "enabled": true,
            "nid": "z6Mkvc3Emiy224mkgPqUVzp7JgHrWopSMSVvp9yCRHmn2zPt",
            "node_online": true,
            "seeds": ["z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7@iris.radicle.network:8776"],
            "seeding_policy": "allow",
            "seeding_scope": "followed",
            "external_addresses": ["veco.bresilla.com:8776"],
            "relay": "auto",
            "onion_mode": "proxy",
            "i2p_mode": "drop",
            "proxy": "127.0.0.1:9050",
            "connected_peers": 5,
            "inbound_peers": 2,
            "outbound_peers": 3,
            "seeded_repos": 12,
            "external_seeded_repos": 4,
            "followed_peers": 3,
            "storage_bytes": 1048576,
            "max_storage_bytes": 2147483648_u64
        });
        let gs = parse_radicle_global_status(&node_json);
        assert!(gs.enabled && gs.node_online);
        assert_eq!(gs.seeding_policy, "allow");
        assert_eq!(gs.onion_mode, "proxy");
        assert_eq!(gs.connected_peers, 5);
        assert_eq!(gs.inbound_peers, 2);
        assert_eq!(gs.outbound_peers, 3);
        assert_eq!(gs.external_seeded_repos, 4);
        assert_eq!(gs.storage_bytes, 1048576);
        assert_eq!(gs.max_storage_bytes, Some(2147483648));
    }

    #[test]
    fn parses_acl_check_decision_with_trace_and_requirements() {
        let payload = serde_json::json!({
            "allowed": false,
            "reason": "force push blocked on main",
            "requirements": ["signed_commits", "ci_pass"],
            "effective_path": "bresilla/halo",
            "trace": [
                {
                    "source": "rule[0]: bresilla/*",
                    "outcome": "match",
                    "detail": "matched owner rule"
                },
                {
                    "source": "branch_guard: main",
                    "outcome": "deny",
                    "detail": "force push denied"
                }
            ]
        });
        let dec = parse_acl_decision(payload);
        assert!(!dec.allowed);
        assert_eq!(dec.reason, "force push blocked on main");
        assert_eq!(dec.effective_path, "bresilla/halo");
        assert_eq!(dec.requirements, vec!["signed_commits", "ci_pass"]);
        assert_eq!(dec.trace.len(), 2);
        assert_eq!(dec.trace[1].outcome, "deny");
    }

    #[test]
    fn parses_cached_primary_language_and_color_from_repo_list() {
        let payload = serde_json::json!({
            "uuid": "00000000-0000-0000-0000-000000000001",
            "path": "bresilla/demo",
            "default_branch": "main",
            "primary_language": "Rust",
            "primary_language_color": "#dea584",
            "stars": ["bresilla"],
            "forks": 2
        });
        let summary = parse_repo_summary(payload, Some("bresilla"));
        assert_eq!(summary.languages.len(), 1);
        assert_eq!(summary.languages[0].name, "Rust");
        assert_eq!(summary.languages[0].color, "#dea584");
    }

    #[test]
    fn parses_unbulleted_prefix_summary_and_flake_metadata() {
        let md = r#"
# Summary

[Introduction](introduction.md)

# Architecture

- [Storage](arch/storage.md)
  - [Blocks](arch/blocks.md)
"#;
        let items = parse_summary_md(md, "docs");
        let mut flat = Vec::new();
        flatten_book_items(&items, 0, &mut flat);
        assert_eq!(flat.len(), 3);
        assert_eq!(flat[0].slug, "introduction");
        assert_eq!(flat[0].path, "docs/introduction.md");
        assert_eq!(flat[1].slug, "arch/storage");
        assert_eq!(flat[2].slug, "arch/blocks");
        assert_eq!(flat[2].depth, 1);

        let flake_nix = r#"{ description = "Artifact store"; inputs = {}; }"#;
        let flake_lock = r#"{
            "nodes": {
                "root": { "inputs": { "nixpkgs": "nixpkgs" } },
                "nixpkgs": {
                    "locked": {
                        "type": "github",
                        "owner": "NixOS",
                        "repo": "nixpkgs",
                        "rev": "abcdef1234567890"
                    }
                }
            }
        }"#;
        let info = parse_flake_info(Some(flake_nix), Some(flake_lock));
        assert_eq!(info.description, "Artifact store");
        assert_eq!(info.inputs.len(), 1);
        assert_eq!(info.inputs[0].name, "nixpkgs");
        assert_eq!(info.inputs[0].rev, "abcdef1234");
    }

    #[test]
    fn parses_radicle_repo_state_global_status_and_heartwood_cobs() {
        let sum = serde_json::json!({
            "repo": {
                "private": false,
                "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5",
                "radicle": {
                    "published": true,
                    "scope": "followed",
                    "delegates": ["did:key:z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7"]
                }
            }
        });
        let global = serde_json::json!({
            "enabled": true,
            "nid": "z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7",
            "node_online": false,
            "seeds": ["z6Mk...@seed.example:8776"],
            "routing_entries": 42,
            "listen_addrs": ["127.0.0.1:8776"],
            "pinned_repos": ["rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5"]
        });
        let gs = parse_radicle_global_status(&global);
        assert!(gs.enabled);
        assert!(!gs.node_online);
        assert_eq!(gs.routing_entries, 42);
        assert_eq!(gs.pinned_repos.len(), 1);

        let st = parse_radicle_repo_state(&sum, None, &global);
        assert!(st.published);
        assert!(!st.node_online);
        assert_eq!(st.scope, "followed");
        assert_eq!(st.synced_seeds, 0);

        let issues_json = serde_json::json!([{
            "id": "abc123456",
            "title": "Heartwood issue",
            "description": "Signed COB",
            "state": { "status": "open" },
            "author": { "id": "did:key:z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7" },
            "labels": ["p2p"],
            "comments": 2,
            "timestamp": 1700000000
        }]);
        let issues = parse_radicle_issues(Some(&issues_json));
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].title, "Heartwood issue");
        assert_eq!(issues[0].state, "open");
        assert_eq!(issues[0].comments_count, 2);

        let patches_json = serde_json::json!([{
            "id": "def789012",
            "title": "Heartwood patch",
            "state": { "status": "merged" },
            "author": { "id": "did:key:z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7" },
            "revisions": [{
                "id": "rev1",
                "base": "1111111",
                "oid": "2222222",
                "reviews": [{
                    "id": "rv1",
                    "author": { "id": "did:key:z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7" },
                    "verdict": "accept",
                    "summary": "LGTM"
                }]
            }],
            "merges": [{}]
        }]);
        let patches = parse_radicle_patches(Some(&patches_json));
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].state, "merged");
        assert_eq!(patches[0].merges_count, 1);
        assert_eq!(patches[0].revisions[0].reviews[0].verdict, "accept");
    }

    #[test]
    fn parse_radicle_repo_state_matches_real_veco_radicle_status_shape() {
        let sum = serde_json::json!({
            "repo": {
                "path": "alice/demo",
                "private": false,
                "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5",
                "radicle": {
                    "published": true,
                    "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5",
                    "delegates": ["did:key:z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7"]
                }
            }
        });
        let rad_detail = serde_json::json!({
            "enabled": true,
            "nid": "z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7",
            "node_online": true,
            "seeds": [],
            "repo": {
                "path": "alice/demo",
                "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5",
                "published": true,
                "delegates": [
                    "did:key:z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7",
                    "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"
                ],
                "threshold": 2,
                "scope": "followed",
                "issue_count": 3,
                "patch_count": 2,
                "in_storage": false,
                "last_sync_at": "2026-04-01T00:00:00Z"
            }
        });
        let global = serde_json::json!({
            "enabled": true,
            "node_online": true,
            "seeds": ["z6Mk...@seed.example:8776"],
            "seeding_scope": "all"
        });
        let st = parse_radicle_repo_state(&sum, Some(&rad_detail), &global);
        assert!(st.published);
        assert!(!st.in_storage);
        assert_eq!(st.rid.as_deref(), Some("rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5"));
        assert_eq!(st.issues_cob_count, 3);
        assert_eq!(st.patches_cob_count, 2);
        assert_eq!(st.threshold, 2);
        assert_eq!(st.scope, "followed");
        assert_eq!(st.delegates.len(), 2);
        assert_eq!(st.last_sync_at.as_deref(), Some("2026-04-01T00:00:00Z"));
    }

    #[test]
    fn raw_content_type_sanitizer_and_public_base_url_security() {
        assert_eq!(
            sanitize_raw_content_type("index.html", "text/html; charset=utf-8"),
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            sanitize_raw_content_type("icon.svg", "image/svg+xml"),
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            sanitize_raw_content_type("app.js", "text/javascript"),
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            sanitize_raw_content_type("photo.png", "image/png"),
            "image/png"
        );
        assert_eq!(
            public_veco_base_url(Some("http://127.0.0.1:8080")),
            "https://veco.bresilla.com"
        );
        assert_eq!(
            public_veco_base_url(Some("http://10.0.0.5:3000")),
            "https://veco.bresilla.com"
        );
        assert_eq!(
            public_veco_base_url(Some("https://git.example.org/")),
            "https://git.example.org"
        );
    }

    #[tokio::test]
    async fn build_headers_prevents_confused_deputy_and_uses_x_proxy_secret() {
        let dir = std::env::temp_dir().join(format!("halo-veco-hdr-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tok_path = dir.join("token");
        let sec_path = dir.join("secret");
        std::fs::write(&tok_path, "super-admin-pat").unwrap();
        std::fs::write(&sec_path, "shared-proxy-secret").unwrap();

        let backend_with_secret = VecoBackend::new(
            reqwest::Client::new(),
            None,
            Some("http://127.0.0.1:9999".to_owned()),
            TokenFileLoader::new(Some(tok_path.clone())),
            TokenFileLoader::new(Some(sec_path)),
            BffCache::new(Duration::from_secs(5), 64),
        );
        let anon_hdrs = backend_with_secret
            .build_headers(&Identity::default(), None)
            .await;
        assert!(
            !anon_hdrs.iter().any(|(k, _)| k == "x-proxy-secret"),
            "anonymous requests must never send x-proxy-secret"
        );
        assert!(!anon_hdrs.iter().any(|(k, _)| k == "x-halo-proxy-secret"));
        assert!(
            !anon_hdrs.iter().any(|(k, _)| k == "authorization"),
            "anonymous requests must never carry static bearer token"
        );

        let user_id = Identity {
            user: Some("bob".to_owned()),
            roles: BTreeSet::new(),
        };
        let bob_secret_hdrs = backend_with_secret.build_headers(&user_id, None).await;
        assert!(
            bob_secret_hdrs
                .iter()
                .any(|(k, v)| k == "x-proxy-secret" && v == "shared-proxy-secret")
        );

        // service_admin_identity must NEVER adopt caller.user or promote an end-user.
        let svc_admin = backend_with_secret.service_admin_identity(&user_id);
        assert_eq!(svc_admin.user.as_deref(), Some("bresilla"));
        assert!(svc_admin.roles.contains("veco_admin"));
        assert_eq!(svc_admin.roles.len(), 1);

        let backend_no_secret = VecoBackend::new(
            reqwest::Client::new(),
            None,
            Some("http://127.0.0.1:9999".to_owned()),
            TokenFileLoader::new(Some(tok_path.clone())),
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 64),
        );
        let bob_hdrs = backend_no_secret.build_headers(&user_id, None).await;
        assert!(
            !bob_hdrs.iter().any(|(k, _)| k == "authorization"),
            "non-admin end-user requests must never carry static admin bearer token"
        );

        let mut admin_roles = BTreeSet::new();
        admin_roles.insert("veco_admin".to_owned());
        let admin_id = Identity {
            user: Some("bresilla".to_owned()),
            roles: admin_roles,
        };
        let admin_hdrs = backend_no_secret.build_headers(&admin_id, None).await;
        assert!(
            admin_hdrs
                .iter()
                .any(|(k, v)| k == "authorization" && v == "Bearer super-admin-pat")
        );

        // Over UDS (http_url = None), static admin bearer token must never be attached.
        let backend_uds = VecoBackend::new(
            reqwest::Client::new(),
            Some(dir.join("veco.sock")),
            None,
            TokenFileLoader::new(Some(tok_path)),
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 64),
        );
        let uds_admin_hdrs = backend_uds.build_headers(&admin_id, None).await;
        assert!(
            !uds_admin_hdrs.iter().any(|(k, _)| k == "authorization"),
            "UDS transport must not send static bearer token"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sse_line_parser_handles_split_utf8_crlf_and_comments() {
        let mut parser = SseLineParser::default();
        let payload = "event: push\r\nid: 7\r\n:keepalive\r\ndata: {\"msg\":\"héllo 🚀\"}\r\n\r\n";
        let bytes = payload.as_bytes();
        // Split right in the middle of the 4-byte emoji UTF-8 sequence.
        let split_at = payload.find('🚀').unwrap() + 2;
        let evs1 = parser.push_bytes(&bytes[..split_at]);
        assert!(evs1.is_empty());
        let evs2 = parser.push_bytes(&bytes[split_at..]);
        assert_eq!(evs2.len(), 1);
    }

    #[tokio::test]
    async fn router_enforces_raw_file_security_headers_and_radicle_admin_guards() {
        use axum::routing::get;
        use halo_plugin::bff::HostAuth;

        struct MockAuth;
        impl HostAuth for MockAuth {
            fn resolve_identity(&self, headers: &HeaderMap) -> Identity {
                let user = headers
                    .get("x-test-user")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let mut roles = BTreeSet::new();
                if let Some(r) = headers.get("x-test-role").and_then(|v| v.to_str().ok()) {
                    roles.insert(r.to_owned());
                }
                Identity { user, roles }
            }
            fn check_same_origin(&self, _headers: &HeaderMap) -> BffResult<()> {
                Ok(())
            }
            fn verify_csrf(&self, _headers: &HeaderMap) -> bool {
                true
            }
        }

        let upstream = Router::new()
            .route(
                "/api/v1/veco/repo/alice/demo/-/raw",
                get(|| async {
                    (
                        [(axum_header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        "<script>alert(1)</script>",
                    )
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/badge/ci.svg",
                get(|| async { "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>" }),
            );
        let up_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        let up_srv = tokio::spawn(async move {
            let _ = axum::serve(up_listener, upstream).await;
        });

        let host = Arc::new(BffHost {
            app_id: "halo-test".to_owned(),
            mode_is_fixture: false,
            http: reqwest::Client::new(),
            cache: BffCache::new(Duration::from_secs(5), 64),
            auth: Arc::new(MockAuth),
        });
        let plugin = VecoPlugin::new(VecoPluginConfig {
            socket_path: None,
            http_url: Some(format!("http://{up_addr}")),
            ..Default::default()
        });
        let router = plugin.router(host).unwrap();
        let bff_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bff_addr = bff_listener.local_addr().unwrap();
        let bff_srv = tokio::spawn(async move {
            let _ = axum::serve(bff_listener, router).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{bff_addr}");

        // Raw HTML must be downgraded to text/plain with strict CSP sandbox, nosniff, and no-store.
        let html_resp = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/raw?path=index.html"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(html_resp.status(), 200);
        assert_eq!(
            html_resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("text/plain; charset=utf-8")
        );
        assert_eq!(
            html_resp
                .headers()
                .get("content-security-policy")
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; sandbox")
        );
        assert_eq!(
            html_resp
                .headers()
                .get("x-content-type-options")
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert!(
            html_resp
                .headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("private") && v.contains("no-store"))
        );

        // Raw PDF must force Content-Disposition: attachment.
        let pdf_resp = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/raw?path=doc.pdf"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(pdf_resp.status(), 200);
        assert!(
            pdf_resp
                .headers()
                .get("content-disposition")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("attachment"))
        );

        // Badge SVG must carry CSP sandbox + nosniff.
        let badge_resp = client
            .get(format!("{base}/bff/v1/veco/repo/alice%2Fdemo/badge/ci.svg"))
            .send()
            .await
            .unwrap();
        assert_eq!(badge_resp.status(), 200);
        assert_eq!(
            badge_resp
                .headers()
                .get("content-security-policy")
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; sandbox")
        );
        assert_eq!(
            badge_resp
                .headers()
                .get("x-content-type-options")
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );

        // Radicle admin endpoints must return 401 anonymous and 403 for non-admin user.
        for (method, path, body) in [
            ("GET", "/bff/v1/veco/radicle/debug", None),
            (
                "POST",
                "/bff/v1/veco/radicle/seed",
                Some(serde_json::json!({ "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5" })),
            ),
            (
                "POST",
                "/bff/v1/veco/radicle/connect",
                Some(serde_json::json!({ "addr": "z6Mk@127.0.0.1:8776" })),
            ),
        ] {
            let anon_req = match method {
                "POST" => client
                    .post(format!("{base}{path}"))
                    .json(&body.as_ref().unwrap()),
                _ => client.get(format!("{base}{path}")),
            };
            assert_eq!(
                anon_req.send().await.unwrap().status(),
                401,
                "anonymous must get 401 on {method} {path}"
            );
            let bob_req = match method {
                "POST" => client
                    .post(format!("{base}{path}"))
                    .header("x-test-user", "bob")
                    .json(&body.as_ref().unwrap()),
                _ => client
                    .get(format!("{base}{path}"))
                    .header("x-test-user", "bob"),
            };
            assert_eq!(
                bob_req.send().await.unwrap().status(),
                403,
                "non-admin must get 403 on {method} {path}"
            );
        }

        bff_srv.abort();
        up_srv.abort();
    }

    #[tokio::test]
    async fn radicle_external_repo_and_blob_parse_real_seed_api_shapes() {
        use axum::routing::get;

        let rid = "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5";
        let mock = Router::new()
            .route(
                "/api/v1/radicle/repos/{rid}",
                get(|| async {
                    Json(serde_json::json!({
                        "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5",
                        "payloads": {
                            "xyz.radicle.project": {
                                "data": {
                                    "name": "heartwood",
                                    "description": "Radicle protocol",
                                    "defaultBranch": "master"
                                },
                                "meta": { "head": "abcdef1234567890" }
                            }
                        },
                        "delegates": ["did:key:z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7"],
                        "threshold": 1,
                        "visibility": { "type": "public" },
                        "head": "abcdef1234567890",
                        "seeding": 4
                    }))
                }),
            )
            .route(
                "/api/v1/radicle/repos/{rid}/remotes",
                get(|| async { Json(serde_json::json!([])) }),
            )
            .route(
                "/api/v1/radicle/repos/{rid}/readme/{rev}",
                get(|| async {
                    Json(serde_json::json!({
                        "path": "README.md",
                        "oid": "1111111",
                        "content": "# Heartwood\n<script>alert(1)</script>\nHello"
                    }))
                }),
            )
            .route(
                "/api/v1/radicle/repos/{rid}/tree/{rev}",
                get(|| async { Json(serde_json::json!({ "entries": [] })) }),
            )
            .route(
                "/api/v1/radicle/repos/{rid}/commits",
                get(|| async { Json(serde_json::json!([])) }),
            )
            .route(
                "/api/v1/radicle/repos/{rid}/issues",
                get(|| async { Json(serde_json::json!([])) }),
            )
            .route(
                "/api/v1/radicle/repos/{rid}/patches",
                get(|| async { Json(serde_json::json!([])) }),
            )
            .route(
                "/api/v1/veco/rad/repos/{rid}/seeds",
                get(|| async { Json(serde_json::json!([])) }),
            )
            .route(
                "/api/v1/veco/rad/status",
                get(|| async {
                    Json(serde_json::json!({ "nid": "z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7" }))
                }),
            )
            .route(
                "/api/v1/veco/rad/repos",
                get(|| async {
                    Json(serde_json::json!([{
                        "rid": "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5",
                        "kind": "local_hosted",
                        "veco_path": "alice/heartwood",
                        "policy": "allow",
                        "scope": "all",
                        "remotes_count": 1,
                        "disk_bytes": 100,
                        "in_storage": true
                    }]))
                }),
            )
            .route(
                "/api/v1/radicle/repos/{rid}/blob/{rev}/{*path}",
                get(|| async {
                    Json(serde_json::json!({
                        "path": "src/lib.rs",
                        "oid": "2222222",
                        "rev": "abcdef1234567890",
                        "size": 12,
                        "is_binary": false,
                        "text": "fn main() {}"
                    }))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, mock).await;
        });

        let backend = VecoBackend::new(
            reqwest::Client::new(),
            None,
            Some(format!("http://{addr}")),
            TokenFileLoader::new(None),
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 64),
        );

        let detail = backend
            .radicle_external_repo(&Identity::default(), rid, None)
            .await
            .unwrap();
        assert_eq!(detail.name, "heartwood");
        assert_eq!(detail.description, "Radicle protocol");
        assert_eq!(detail.default_branch, "master");
        assert_eq!(detail.veco_path.as_deref(), Some("alice/heartwood"));
        assert!(!detail.git_http_url.contains("127.0.0.1"));
        let html = detail.readme_html.as_deref().unwrap();
        assert!(html.contains("Heartwood"));
        assert!(!html.contains("<script>"));

        let blob = backend
            .radicle_external_blob(&Identity::default(), rid, Some("head"), "src/lib.rs")
            .await
            .unwrap();
        assert_eq!(blob.content, "fn main() {}");
        assert!(!blob.binary);
        assert_eq!(blob.rev, "abcdef1234567890");

        // Invalid RID rejected with 400 before hitting upstream.
        assert!(
            backend
                .radicle_external_repo(&Identity::default(), "not-a-rid", None)
                .await
                .is_err()
        );

        srv.abort();
    }

    #[test]
    fn parse_branch_protections_reads_require_signed_commits() {
        let rec = serde_json::json!({
            "branch_protections": [
                {
                    "id": "protect:alice/demo:main",
                    "branch_pattern": "main",
                    "block_force_push": true,
                    "require_approvals": 2,
                    "require_ci": true,
                    "require_signed_commits": true
                },
                {
                    "id": "protect:alice/demo:dev",
                    "pattern": "dev",
                    "block_force_push": false,
                    "require_approvals": 0,
                    "require_ci": false
                }
            ]
        });
        let rules = parse_branch_protections(&rec);
        assert_eq!(rules.len(), 2);
        assert!(rules[0].require_signed_commits);
        assert_eq!(rules[0].require_approvals, 2);
        assert!(!rules[1].require_signed_commits);
        assert_eq!(rules[1].branch_pattern, "dev");
    }

    #[tokio::test]
    async fn router_wires_fixed_seams_tracker_ci_and_release_routes() {
        use axum::routing::{delete, get, patch, post};
        use halo_plugin::bff::HostAuth;
        use tokio::sync::Mutex;

        struct MockAuth;
        impl HostAuth for MockAuth {
            fn resolve_identity(&self, headers: &HeaderMap) -> Identity {
                let user = headers
                    .get("x-test-user")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                Identity {
                    user,
                    roles: BTreeSet::new(),
                }
            }
            fn check_same_origin(&self, _headers: &HeaderMap) -> BffResult<()> {
                Ok(())
            }
            fn verify_csrf(&self, _headers: &HeaderMap) -> bool {
                true
            }
        }

        let captured: Arc<Mutex<Vec<(String, String, serde_json::Value)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let cap = Arc::clone(&captured);

        let record_post = move |label: &'static str| {
            let cap = Arc::clone(&cap);
            move |Json(body): Json<serde_json::Value>| {
                let cap = Arc::clone(&cap);
                async move {
                    cap.lock().await.push(("POST".into(), label.into(), body));
                    Json(serde_json::json!({ "ok": true }))
                }
            }
        };

        let cap_del_lbl = Arc::clone(&captured);
        let cap_del_ms = Arc::clone(&captured);
        let cap_prof = Arc::clone(&captured);
        let cap_gpg_add = Arc::clone(&captured);
        let cap_gpg_del = Arc::clone(&captured);

        let upstream = Router::new()
            .route(
                "/api/v1/veco/repo/alice/demo/-/branch-protections",
                post(record_post("branch-protections")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/labels",
                delete(move |Query(q): Query<HashMap<String, String>>| {
                    let cap = Arc::clone(&cap_del_lbl);
                    async move {
                        cap.lock().await.push((
                            "DELETE".into(),
                            "labels".into(),
                            serde_json::json!(q),
                        ));
                        Json(serde_json::json!({ "deleted": true }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/milestones",
                delete(move |Query(q): Query<HashMap<String, String>>| {
                    let cap = Arc::clone(&cap_del_ms);
                    async move {
                        cap.lock().await.push((
                            "DELETE".into(),
                            "milestones".into(),
                            serde_json::json!(q),
                        ));
                        Json(serde_json::json!({ "deleted": true }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/users/alice/profile",
                patch(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_prof);
                    async move {
                        cap.lock()
                            .await
                            .push(("PATCH".into(), "profile".into(), body));
                        Json(serde_json::json!({ "username": "alice" }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/users/alice/gpg",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_gpg_add);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "gpg-add".into(), body));
                        Json(serde_json::json!({ "id": "k1" }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/users/alice/gpg/{id}",
                delete(move |Path(id): Path<String>| {
                    let cap = Arc::clone(&cap_gpg_del);
                    async move {
                        cap.lock().await.push((
                            "DELETE".into(),
                            "gpg-del".into(),
                            serde_json::json!({ "id": id }),
                        ));
                        Json(serde_json::json!({ "deleted": true }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/ci/trigger",
                post(record_post("ci/trigger")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/ci/runs",
                get(|| async {
                    Json(serde_json::json!([{
                        "id": "run-42",
                        "status": "building",
                        "commit_oid": "deadbeef1234",
                        "branch": "feat/x",
                        "started_at": "2026-04-01T12:00:00Z",
                        "url": "https://cast.example/runs/run-42"
                    }]))
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/ci/runs/cancel",
                post(record_post("ci/runs/cancel")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/releases",
                get(|| async {
                    Json(serde_json::json!([{
                        "tag": "v1.0.0-rc1",
                        "title": "RC 1",
                        "body": "notes",
                        "draft": true,
                        "prerelease": true,
                        "author": "alice",
                        "created_at": "2026-04-01T00:00:00Z"
                    }]))
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/releases/links",
                get(|| async { Json(serde_json::json!([])) }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/release",
                post(record_post("release")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/release/edit",
                post(record_post("release/edit")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/edit",
                post(record_post("issues/edit")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/milestone",
                post(record_post("issues/milestone")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/pin",
                post(record_post("issues/pin")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/lock",
                post(record_post("issues/lock")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/comment/edit",
                post(record_post("issues/comment/edit")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/delete",
                post(record_post("issues/delete")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/transfer",
                post(record_post("issues/transfer")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/edit",
                post(record_post("patches/edit")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/label",
                post(record_post("patches/label")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/milestone",
                post(record_post("patches/milestone")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/lock",
                post(record_post("patches/lock")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/comment/edit",
                post(record_post("patches/comment/edit")),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/update-branch",
                post(record_post("patches/update-branch")),
            )
            .route(
                "/api/v1/veco/search/issues",
                get(|| async {
                    Json(serde_json::json!([{
                        "repo_path": "alice/demo",
                        "id": "iss-1",
                        "number": 7,
                        "title": "Fix bug",
                        "description": "details",
                        "state": "open",
                        "author": "alice",
                        "labels": ["bug"],
                        "milestone": "v1.0",
                        "pinned": true,
                        "locked": false,
                        "created_at": "2026-04-01T00:00:00Z",
                        "updated_at": "2026-04-02T00:00:00Z"
                    }]))
                }),
            )
            .route(
                "/api/v1/veco/search/patches",
                get(|| async {
                    Json(serde_json::json!([{
                        "repo_path": "alice/demo",
                        "id": "pat-1",
                        "number": 3,
                        "title": "Add feature",
                        "description": "body",
                        "state": "open",
                        "author": "alice",
                        "head_branch": "feat/a",
                        "base_branch": "main",
                        "labels": ["feat"],
                        "milestone": "v1.0",
                        "locked": true,
                        "created_at": "2026-04-01T00:00:00Z",
                        "updated_at": "2026-04-02T00:00:00Z"
                    }]))
                }),
            );

        let up_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        let up_srv = tokio::spawn(async move {
            let _ = axum::serve(up_listener, upstream).await;
        });

        let host = Arc::new(BffHost {
            app_id: "halo-test".to_owned(),
            mode_is_fixture: true,
            http: reqwest::Client::new(),
            cache: BffCache::new(Duration::from_secs(5), 64),
            auth: Arc::new(MockAuth),
        });
        let plugin = VecoPlugin::new(VecoPluginConfig {
            socket_path: None,
            http_url: Some(format!("http://{up_addr}")),
            ..Default::default()
        });
        let router = plugin.router(host).unwrap();
        let bff_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bff_addr = bff_listener.local_addr().unwrap();
        let bff_srv = tokio::spawn(async move {
            let _ = axum::serve(bff_listener, router).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{bff_addr}");
        let post_ok = |path: String, body: serde_json::Value| {
            let client = client.clone();
            let base = base.clone();
            async move {
                let resp = client
                    .post(format!("{base}{path}"))
                    .header("x-test-user", "alice")
                    .json(&body)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 200, "POST {path} failed");
            }
        };

        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/branch-protections".into(),
            serde_json::json!({
                "branch_pattern": "main",
                "block_force_push": true,
                "require_approvals": 1,
                "require_ci": true,
                "require_signed_commits": true
            }),
        )
        .await;

        assert_eq!(
            client
                .delete(format!("{base}/bff/v1/veco/repo/alice%2Fdemo/labels/bug"))
                .header("x-test-user", "alice")
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(
            client
                .delete(format!(
                    "{base}/bff/v1/veco/repo/alice%2Fdemo/milestones/v1.0"
                ))
                .header("x-test-user", "alice")
                .send()
                .await
                .unwrap()
                .status(),
            200
        );

        post_ok(
            "/bff/v1/veco/user/profile".into(),
            serde_json::json!({ "full_name": "Alice", "bio": "dev" }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/user/gpg-keys".into(),
            serde_json::json!({ "key_id": "ABCD1234", "public_key": "-----BEGIN PGP-----" }),
        )
        .await;
        assert_eq!(
            client
                .delete(format!("{base}/bff/v1/veco/user/gpg-keys/ABCD1234"))
                .header("x-test-user", "alice")
                .send()
                .await
                .unwrap()
                .status(),
            200
        );

        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/ci/trigger".into(),
            serde_json::json!({ "git_ref": "main", "commit": "abc1234" }),
        )
        .await;
        let runs: Vec<CastRunSummary> = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/ci/runs?branch=feat%2Fx"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].id, "run-42");
        assert_eq!(runs[0].commit, "deadbeef1234");
        assert_eq!(runs[0].ref_name, "feat/x");
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/ci/runs/cancel".into(),
            serde_json::json!({ "id": "run-42" }),
        )
        .await;

        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/releases".into(),
            serde_json::json!({
                "tag_name": "v1.0.0-rc1",
                "title": "RC 1",
                "body": "notes",
                "draft": true,
                "prerelease": true
            }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/releases/edit".into(),
            serde_json::json!({
                "tag_name": "v1.0.0-rc1",
                "title": "RC 1 edited",
                "body": "updated",
                "draft": false,
                "prerelease": true
            }),
        )
        .await;
        let rels: Vec<GitRelease> = client
            .get(format!("{base}/bff/v1/veco/repo/alice%2Fdemo/releases"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(rels.len(), 1);
        assert!(rels[0].draft);
        assert!(rels[0].prerelease);

        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/issues/edit".into(),
            serde_json::json!({ "id": "1", "title": "New", "body": "Body" }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/issues/milestone".into(),
            serde_json::json!({ "id": "1", "milestone": "v1.0" }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/issues/pin".into(),
            serde_json::json!({ "id": "1", "pinned": true }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/issues/lock".into(),
            serde_json::json!({ "id": "1", "locked": true }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/issues/comment/edit".into(),
            serde_json::json!({ "id": "1", "comment_id": "c1", "body": "edited" }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/issues/transfer".into(),
            serde_json::json!({ "id": "1", "dst": "alice/other" }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/issues/delete".into(),
            serde_json::json!({ "id": "1" }),
        )
        .await;

        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/patches/edit".into(),
            serde_json::json!({ "id": "2", "title": "T", "body": "B", "base": "main" }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/patches/label".into(),
            serde_json::json!({ "id": "2", "add": ["feat"], "remove": [] }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/patches/milestone".into(),
            serde_json::json!({ "id": "2", "milestone": "v1.0" }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/patches/lock".into(),
            serde_json::json!({ "id": "2", "locked": true }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/patches/comment/edit".into(),
            serde_json::json!({ "id": "2", "comment_id": "c2", "body": null }),
        )
        .await;
        post_ok(
            "/bff/v1/veco/repo/alice%2Fdemo/patches/update-branch".into(),
            serde_json::json!({ "id": "2", "rebase": true }),
        )
        .await;

        let issue_hits: Vec<GlobalIssueItem> = client
            .get(format!("{base}/bff/v1/veco/search/issues?q=bug"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(issue_hits.len(), 1);
        assert_eq!(issue_hits[0].repo, "alice/demo");
        assert!(issue_hits[0].issue.pinned);
        assert_eq!(issue_hits[0].issue.milestone.as_deref(), Some("v1.0"));

        let patch_hits: Vec<GlobalPatchItem> = client
            .get(format!("{base}/bff/v1/veco/search/patches?q=feature"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patch_hits.len(), 1);
        assert_eq!(patch_hits[0].repo, "alice/demo");
        assert!(patch_hits[0].patch.locked);
        assert_eq!(patch_hits[0].patch.milestone.as_deref(), Some("v1.0"));

        let log = captured.lock().await;
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST" && k == "branch-protections" && v["require_signed_commits"] == true
        }));
        assert!(
            log.iter()
                .any(|(m, k, v)| m == "DELETE" && k == "labels" && v["name"] == "bug")
        );
        assert!(
            log.iter()
                .any(|(m, k, v)| m == "DELETE" && k == "milestones" && v["name"] == "v1.0")
        );
        assert!(
            log.iter()
                .any(|(m, k, v)| m == "PATCH" && k == "profile" && v["display_name"] == "Alice")
        );
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST" && k == "gpg-add" && v["key"] == "-----BEGIN PGP-----"
        }));
        assert!(
            log.iter()
                .any(|(m, k, v)| m == "DELETE" && k == "gpg-del" && v["id"] == "ABCD1234")
        );
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST" && k == "ci/trigger" && v["ref_name"] == "main" && v["commit"] == "abc1234"
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST" && k == "release" && v["draft"] == true && v["prerelease"] == true
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST" && k == "release/edit" && v["tag"] == "v1.0.0-rc1" && v["draft"] == false
        }));
        assert!(
            log.iter().any(|(m, k, v)| m == "POST"
                && k == "patches/update-branch"
                && v["rebase"] == true)
        );
        assert!(
            log.iter()
                .any(|(m, k, v)| m == "POST" && k == "ci/runs/cancel" && v["id"] == "run-42")
        );

        bff_srv.abort();
        up_srv.abort();
    }

    #[test]
    fn rewrites_veco_release_asset_urls_and_keeps_external_links() {
        let rewritten_num = rewrite_veco_release_asset_url(
            "alice/demo",
            "v1.0.0",
            "app-linux.tar.zst",
            "https://veco.bresilla.com/api/v1/repos/alice/demo/releases/98765/assets/app-linux.tar.zst",
        );
        assert_eq!(
            rewritten_num,
            "/bff/v1/veco/repo/alice%2Fdemo/releases/v1.0.0/assets/app-linux.tar.zst"
        );

        let rewritten_tag = rewrite_veco_release_asset_url(
            "org/sub/demo",
            "v2.0.0",
            "pkg.bin",
            "/api/v1/repos/org/sub/demo/releases/v2.0.0/assets/pkg.bin",
        );
        assert_eq!(
            rewritten_tag,
            "/bff/v1/veco/repo/org%2Fsub%2Fdemo/releases/v2.0.0/assets/pkg.bin"
        );

        let external = rewrite_veco_release_asset_url(
            "alice/demo",
            "v1.0.0",
            "app.tar.gz",
            "https://github.com/alice/demo/releases/download/v1.0.0/app.tar.gz",
        );
        assert_eq!(
            external,
            "https://github.com/alice/demo/releases/download/v1.0.0/app.tar.gz"
        );

        let other_repo = rewrite_veco_release_asset_url(
            "alice/demo",
            "v1.0.0",
            "app.bin",
            "https://veco.bresilla.com/api/v1/repos/bob/other/releases/1/assets/app.bin",
        );
        assert_eq!(
            other_repo,
            "https://veco.bresilla.com/api/v1/repos/bob/other/releases/1/assets/app.bin"
        );
    }

    #[test]
    fn multipart_boundary_is_unique_and_avoids_payload_collisions() {
        let b1 = make_multipart_boundary(b"hello");
        let b2 = make_multipart_boundary(b"hello");
        assert_ne!(b1, b2);
        let payload = format!("prefix--{b1}--suffix").into_bytes();
        let b3 = make_multipart_boundary(&payload);
        assert!(!payload.windows(b3.len()).any(|w| w == b3.as_bytes()));
    }

    #[tokio::test]
    async fn validates_repo_paths_gpg_fields_and_ci_runs_state_query() {
        use axum::routing::{delete, get};
        use tokio::sync::Mutex;

        type QueryLog = Arc<Mutex<Vec<(String, HashMap<String, String>)>>>;
        let seen_queries: QueryLog = Arc::new(Mutex::new(Vec::new()));
        let q_ci = Arc::clone(&seen_queries);
        let q_lbl = Arc::clone(&seen_queries);

        let upstream = Router::new()
            .route(
                "/api/v1/veco/repo/alice/demo/-/ci/runs",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let q_ci = Arc::clone(&q_ci);
                    async move {
                        q_ci.lock().await.push(("ci/runs".into(), q));
                        Json(serde_json::json!([]))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/labels",
                delete(move |Query(q): Query<HashMap<String, String>>| {
                    let q_lbl = Arc::clone(&q_lbl);
                    async move {
                        q_lbl.lock().await.push(("labels".into(), q));
                        Json(serde_json::json!({ "deleted": true }))
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, upstream).await;
        });

        let backend = VecoBackend::new(
            reqwest::Client::new(),
            None,
            Some(format!("http://{addr}")),
            TokenFileLoader::new(None),
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 64),
        );
        let caller = Identity {
            user: Some("alice".to_owned()),
            roles: BTreeSet::new(),
        };

        for bad_repo in ["../etc/passwd", "alice/../secret", "single", ""] {
            assert!(
                backend
                    .upload_release_asset(
                        &caller,
                        bad_repo,
                        "v1",
                        "a.bin",
                        Bytes::from_static(b"x")
                    )
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .edit_issue(
                        &caller,
                        bad_repo,
                        &EditIssueReq {
                            id: "1".into(),
                            title: Some("t".into()),
                            body: None,
                        },
                    )
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .transfer_issue(
                        &caller,
                        bad_repo,
                        &TransferIssueReq {
                            id: "1".into(),
                            dst: "alice/other".into(),
                        },
                    )
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .edit_patch(
                        &caller,
                        bad_repo,
                        &EditPatchReq {
                            id: "1".into(),
                            title: Some("t".into()),
                            body: None,
                            base: None,
                        },
                    )
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .create_release(
                        &caller,
                        bad_repo,
                        &CreateReleaseReq {
                            tag_name: "v1".into(),
                            title: "v1".into(),
                            body: String::new(),
                            draft: false,
                            prerelease: false,
                        },
                    )
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .edit_release(
                        &caller,
                        bad_repo,
                        &EditReleaseReq {
                            tag_name: "v1".into(),
                            title: "v1".into(),
                            body: String::new(),
                            draft: None,
                            prerelease: None,
                        },
                    )
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .add_branch_protection(
                        &caller,
                        bad_repo,
                        &BranchProtectionReq {
                            branch_pattern: "main".into(),
                            block_force_push: true,
                            require_approvals: 1,
                            require_ci: false,
                            require_signed_commits: true,
                            require_codeowners: false,
                        },
                    )
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .delete_label(&caller, bad_repo, "bug")
                    .await
                    .is_err()
            );
            assert!(
                backend
                    .delete_milestone(&caller, bad_repo, "v1")
                    .await
                    .is_err()
            );
        }

        assert!(
            backend
                .add_gpg_key(
                    &caller,
                    &AddGpgKeyReq {
                        key_id: "ABCD1234".into(),
                        public_key: String::new(),
                        email: String::new(),
                    },
                )
                .await
                .is_err()
        );
        assert!(
            backend
                .add_gpg_key(
                    &caller,
                    &AddGpgKeyReq {
                        key_id: String::new(),
                        public_key: "-----BEGIN PGP-----".into(),
                        email: String::new(),
                    },
                )
                .await
                .is_err()
        );

        let _ = backend
            .ci_runs(
                &caller,
                "alice/demo",
                Some("main"),
                Some("failed"),
                Some(10),
            )
            .await
            .unwrap();
        let _ = backend
            .delete_label(&caller, "alice/demo", "100% done")
            .await
            .unwrap();

        let qs = seen_queries.lock().await;
        let ci_q = qs
            .iter()
            .find(|(k, _)| k == "ci/runs")
            .map(|(_, m)| m)
            .unwrap();
        assert_eq!(ci_q.get("state").map(String::as_str), Some("failed"));
        assert!(!ci_q.contains_key("status"));
        assert_eq!(ci_q.get("branch").map(String::as_str), Some("main"));
        let lbl_q = qs
            .iter()
            .find(|(k, _)| k == "labels")
            .map(|(_, m)| m)
            .unwrap();
        assert_eq!(lbl_q.get("name").map(String::as_str), Some("100% done"));

        srv.abort();
    }

    #[tokio::test]
    async fn phase2_jj_bff_routes_wire_interdiff_evolog_ops_undo_and_stacks() {
        use axum::routing::{get, post};
        use halo_plugin::bff::HostAuth;
        use tokio::sync::Mutex;

        struct MockAuth;
        impl HostAuth for MockAuth {
            fn resolve_identity(&self, headers: &HeaderMap) -> Identity {
                let user = headers
                    .get("x-test-user")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                Identity {
                    user,
                    roles: BTreeSet::new(),
                }
            }
            fn check_same_origin(&self, _headers: &HeaderMap) -> BffResult<()> {
                Ok(())
            }
            fn verify_csrf(&self, _headers: &HeaderMap) -> bool {
                true
            }
        }

        type Log = Arc<Mutex<Vec<(String, String, serde_json::Value)>>>;
        let captured: Log = Arc::new(Mutex::new(Vec::new()));

        let c_interdiff = Arc::clone(&captured);
        let c_evolog = Arc::clone(&captured);
        let c_ops = Arc::clone(&captured);
        let c_undo = Arc::clone(&captured);
        let c_conflicts = Arc::clone(&captured);
        let c_sync = Arc::clone(&captured);
        let c_restack = Arc::clone(&captured);
        let c_merge = Arc::clone(&captured);
        let c_graph = Arc::clone(&captured);

        let upstream = Router::new()
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/interdiff",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let log = Arc::clone(&c_interdiff);
                    async move {
                        log.lock().await.push((
                            "GET".into(),
                            "patches/interdiff".into(),
                            serde_json::json!(q),
                        ));
                        Json(serde_json::json!({
                            "from_base_oid": "1111111",
                            "from_head_oid": "2222222",
                            "to_base_oid": "3333333",
                            "to_head_oid": "4444444",
                            "rebased_from_conflict": true,
                            "files": [{
                                "path": "src/lib.rs",
                                "status": "modified",
                                "additions": 4,
                                "deletions": 2,
                                "patch": "@@ -1,2 +1,4 @@\n-old\n+new"
                            }],
                            "total_additions": 4,
                            "total_deletions": 2
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/jj/evolog",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let log = Arc::clone(&c_evolog);
                    async move {
                        log.lock().await.push((
                            "GET".into(),
                            "jj/evolog".into(),
                            serde_json::json!(q),
                        ));
                        Json(serde_json::json!({
                            "change_id": "kxyz1234",
                            "divergent": true,
                            "visible_commits": ["aaaa1111", "bbbb2222"],
                            "entries": [{
                                "commit_oid": "aaaa1111",
                                "short_oid": "aaaa1111",
                                "change_id": "kxyz1234",
                                "subject": "feat: jj",
                                "author": "alice",
                                "timestamp": "2026-04-01T00:00:00Z",
                                "operation_id": "op001",
                                "operation_description": "import git refs",
                                "is_empty": false,
                                "has_conflict": false,
                                "visible": true,
                                "predecessors": []
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/jj/ops",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let log = Arc::clone(&c_ops);
                    async move {
                        log.lock().await.push((
                            "GET".into(),
                            "jj/ops".into(),
                            serde_json::json!(q),
                        ));
                        Json(serde_json::json!([{
                            "id": "op000123456789",
                            "short_id": "op0001234567",
                            "parents": ["op000000000000"],
                            "description": "web edit README.md",
                            "user": "alice",
                            "hostname": "veco",
                            "timestamp": "2026-04-01T00:00:00Z",
                            "bookmarks": { "main": "aaaa1111" }
                        }]))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/jj/undo",
                post(move |Json(body): Json<serde_json::Value>| {
                    let log = Arc::clone(&c_undo);
                    async move {
                        let dry_run = body
                            .get("dry_run")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false);
                        log.lock()
                            .await
                            .push(("POST".into(), "jj/undo".into(), body));
                        Json(serde_json::json!({
                            "undone_op_id": "op000123456789",
                            "restored_op_id": "op000000000000",
                            "new_op_id": if dry_run { serde_json::Value::Null } else { serde_json::json!("op000999999999") },
                            "dry_run": dry_run,
                            "bookmark_changes": [{
                                "name": "main",
                                "from_oid": "aaaa1111",
                                "to_oid": "00001111"
                            }],
                            "tag_changes": [{
                                "name": "v1.0",
                                "from_oid": "aaaa1111",
                                "to_oid": null
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/jj/conflicts",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let log = Arc::clone(&c_conflicts);
                    async move {
                        log.lock().await.push((
                            "GET".into(),
                            "jj/conflicts".into(),
                            serde_json::json!(q),
                        ));
                        Json(serde_json::json!([{
                            "path": "src/main.rs",
                            "bases": [{ "label": "base", "content": "old\n", "is_binary": false, "absent": false }],
                            "adds": [
                                { "label": "left", "content": "a\n", "is_binary": false, "absent": false },
                                { "label": "right", "content": "b\n", "is_binary": false, "absent": false }
                            ],
                            "conflict_markers": "<<<<<<<\na\n=======\nb\n>>>>>>>"
                        }]))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/stack/sync",
                post(move |Json(body): Json<serde_json::Value>| {
                    let log = Arc::clone(&c_sync);
                    async move {
                        log.lock()
                            .await
                            .push(("POST".into(), "patches/stack/sync".into(), body));
                        Json(serde_json::json!({ "synced": 2 }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/stack/restack",
                post(move |Json(body): Json<serde_json::Value>| {
                    let log = Arc::clone(&c_restack);
                    async move {
                        log.lock().await.push((
                            "POST".into(),
                            "patches/stack/restack".into(),
                            body,
                        ));
                        Json(serde_json::json!({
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
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/stack/merge",
                post(move |Json(body): Json<serde_json::Value>| {
                    let log = Arc::clone(&c_merge);
                    async move {
                        log.lock()
                            .await
                            .push(("POST".into(), "patches/stack/merge".into(), body));
                        Json(serde_json::json!({
                            "stack_id": "auth",
                            "merged": [{
                                "patch_id": "p1",
                                "number": 1,
                                "commit_oid": "999"
                            }],
                            "stopped_at": null,
                            "reason": null
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/graph",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let log = Arc::clone(&c_graph);
                    async move {
                        log.lock()
                            .await
                            .push(("GET".into(), "graph".into(), serde_json::json!(q)));
                        if q.get("revset").map(String::as_str) == Some("bad(") {
                            return (
                                StatusCode::BAD_REQUEST,
                                Json(serde_json::json!({ "error": "invalid revset syntax" })),
                            )
                                .into_response();
                        }
                        Json(serde_json::json!({
                            "commits": [{
                                "oid": "aaaa1111",
                                "subject": "feat: divergent",
                                "author": "alice",
                                "timestamp": "2026-04-01T00:00:00Z",
                                "change_id": "kxyz1234",
                                "divergent": true
                            }]
                        }))
                        .into_response()
                    }
                }),
            );

        let up_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        let up_srv = tokio::spawn(async move {
            let _ = axum::serve(up_listener, upstream).await;
        });

        let host = Arc::new(BffHost {
            app_id: "halo-test".to_owned(),
            mode_is_fixture: true,
            http: reqwest::Client::new(),
            cache: BffCache::new(Duration::from_secs(5), 64),
            auth: Arc::new(MockAuth),
        });
        let plugin = VecoPlugin::new(VecoPluginConfig {
            socket_path: None,
            http_url: Some(format!("http://{up_addr}")),
            ..Default::default()
        });
        let router = plugin.router(host).unwrap();
        let bff_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bff_addr = bff_listener.local_addr().unwrap();
        let bff_srv = tokio::spawn(async move {
            let _ = axum::serve(bff_listener, router).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{bff_addr}");

        // Interdiff
        let idiff: InterdiffResult = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/patches/42/interdiff?from_rev=1&to_rev=2"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(idiff.rebased_from_conflict);
        assert_eq!(idiff.total_additions, 4);
        assert_eq!(idiff.files[0].path, "src/lib.rs");

        // Evolog
        let evolog: EvologReport = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/jj/evolog?change_id=kxyz1234&limit=50"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(evolog.divergent);
        assert_eq!(evolog.entries.len(), 1);

        // Ops
        let ops: Vec<JjOpEntry> = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/jj/ops?limit=50"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(
            ops[0].bookmarks.get("main").map(String::as_str),
            Some("aaaa1111")
        );

        // Conflicts
        let conflicts: Vec<JjFileConflict> = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/jj/conflicts?rev=aaaa1111"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].path, "src/main.rs");
        assert_eq!(conflicts[0].adds.len(), 2);

        // Undo requires auth; dry_run=true preserves BFF cache while dry_run=false invalidates it
        assert_eq!(
            client
                .post(format!("{base}/bff/v1/veco/repo/alice%2Fdemo/jj/undo"))
                .json(&serde_json::json!({ "op_id": "op000123456789", "dry_run": true }))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        plugin
            .backend()
            .cache
            .put_json("veco:sentinel".to_owned(), &serde_json::json!(1))
            .await;
        let undo: JjUndoReport = client
            .post(format!("{base}/bff/v1/veco/repo/alice%2Fdemo/jj/undo"))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "op_id": "op000123456789", "dry_run": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(undo.dry_run);
        assert!(undo.new_op_id.is_none());
        assert_eq!(undo.bookmark_changes.len(), 1);
        assert_eq!(undo.tag_changes.len(), 1);
        assert!(
            plugin
                .backend()
                .cache
                .get_json::<serde_json::Value>("veco:sentinel")
                .await
                .is_some(),
            "dry_run undo must not flush BFF cache"
        );
        let undo_real: JjUndoReport = client
            .post(format!("{base}/bff/v1/veco/repo/alice%2Fdemo/jj/undo"))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "op_id": "op000123456789", "dry_run": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!undo_real.dry_run);
        assert_eq!(undo_real.new_op_id.as_deref(), Some("op000999999999"));
        assert!(
            plugin
                .backend()
                .cache
                .get_json::<serde_json::Value>("veco:sentinel")
                .await
                .is_none(),
            "real undo must invalidate BFF cache"
        );

        // Stack sync, restack, merge (all require auth)
        assert_eq!(
            client
                .post(format!(
                    "{base}/bff/v1/veco/repo/alice%2Fdemo/patches/stack/sync"
                ))
                .json(&serde_json::json!({ "base_branch": "main", "draft": false }))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        let sync_res: serde_json::Value = client
            .post(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/patches/stack/sync"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "base_branch": "main", "draft": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sync_res["synced"], 2);

        let restack: StackRestackReport = client
            .post(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/patches/stack/restack"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "stack_id": "auth" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(restack.stack_id, "auth");
        assert_eq!(restack.restacked.len(), 1);
        assert_eq!(restack.restacked[0].old_head_oid, "111");
        assert_eq!(restack.restacked[0].new_head_oid, "222");
        assert_eq!(restack.restacked[0].change_id, "kxyz1234");
        assert!(restack.restacked[0].has_conflict);

        let merged: StackMergeReport = client
            .post(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/patches/stack/merge"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "patch_id": "p1", "strategy": "rebase", "delete_branches": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(merged.merged.len(), 1);
        assert_eq!(merged.merged[0].commit_oid, "999");

        // Graph forces rev=all when revset is set (even with ref=main) and propagates revset errors
        let graph: Vec<GraphCommitItem> = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fdemo/graph?ref=main&revset=heads(all())"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(graph.len(), 1);
        assert!(graph[0].divergent);
        assert_eq!(
            client
                .get(format!(
                    "{base}/bff/v1/veco/repo/alice%2Fdemo/graph?ref=main&revset=bad("
                ))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );

        // parse_patch_item reads Veco base_oid / head_oid and parse_commit_detail reads jj_conflicts
        let patch = parse_patch_item(
            &serde_json::json!({
                "id": "pat-1",
                "number": 7,
                "title": "Stack item",
                "revisions": [{
                    "id": "r1",
                    "base_oid": "1111111",
                    "head_oid": "2222222",
                    "description": "first rev"
                }]
            }),
            &[],
        );
        assert_eq!(patch.revisions[0].base, "1111111");
        assert_eq!(patch.revisions[0].oid, "2222222");
        let detail = parse_commit_detail(serde_json::json!({
            "commit": { "oid": "aaaa1111", "subject": "conflicted", "author": "alice", "timestamp": 1735689600 },
            "jj_conflicts": [{
                "path": "a.txt",
                "bases": [{ "label": "base", "content": "x", "is_binary": false, "absent": false }],
                "adds": [{ "label": "s1", "content": "y", "is_binary": false, "absent": false }],
                "conflict_markers": "<<<<<<<\ny\n>>>>>>>"
            }]
        }));
        assert_eq!(detail.jj_conflicts.len(), 1);
        assert_eq!(detail.jj_conflicts[0].path, "a.txt");

        // Invalid repo paths rejected on new endpoints
        for bad in ["..%2Fsecret", "alice%2F..%2Fsecret"] {
            assert_eq!(
                client
                    .get(format!("{base}/bff/v1/veco/repo/{bad}/jj/ops"))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
            assert_eq!(
                client
                    .get(format!(
                        "{base}/bff/v1/veco/repo/{bad}/jj/evolog?change_id=abc"
                    ))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
            assert_eq!(
                client
                    .get(format!("{base}/bff/v1/veco/repo/{bad}/patches/1/interdiff"))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
            assert_eq!(
                client
                    .post(format!("{base}/bff/v1/veco/repo/{bad}/jj/undo"))
                    .header("x-test-user", "alice")
                    .json(&serde_json::json!({ "dry_run": true }))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
            assert_eq!(
                client
                    .post(format!("{base}/bff/v1/veco/repo/{bad}/patches/stack/sync"))
                    .header("x-test-user", "alice")
                    .json(&serde_json::json!({}))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
            assert_eq!(
                client
                    .post(format!(
                        "{base}/bff/v1/veco/repo/{bad}/patches/stack/restack"
                    ))
                    .header("x-test-user", "alice")
                    .json(&serde_json::json!({}))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
            assert_eq!(
                client
                    .post(format!("{base}/bff/v1/veco/repo/{bad}/patches/stack/merge"))
                    .header("x-test-user", "alice")
                    .json(&serde_json::json!({ "stack_id": "auth" }))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
        }

        let log = captured.lock().await;
        assert!(log.iter().any(|(m, k, v)| {
            m == "GET"
                && k == "patches/interdiff"
                && v["id"] == "42"
                && v["from_rev"] == "1"
                && v["to_rev"] == "2"
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "GET" && k == "graph" && v["rev"] == "all" && v["revset"] == "heads(all())"
        }));

        bff_srv.abort();
        up_srv.abort();
    }

    #[tokio::test]
    async fn router_wires_phase3_forge_routes_and_auth_guards() {
        use axum::routing::{get, post};
        use halo_plugin::bff::HostAuth;
        use tokio::sync::Mutex;

        struct MockAuth;
        impl HostAuth for MockAuth {
            fn resolve_identity(&self, headers: &HeaderMap) -> Identity {
                let user = headers
                    .get("x-test-user")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                Identity {
                    user,
                    roles: BTreeSet::new(),
                }
            }
            fn check_same_origin(&self, _headers: &HeaderMap) -> BffResult<()> {
                Ok(())
            }
            fn verify_csrf(&self, _headers: &HeaderMap) -> bool {
                true
            }
        }

        let captured: Arc<Mutex<Vec<(String, String, serde_json::Value)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let cap_patch = Arc::clone(&captured);
        let cap_bp = Arc::clone(&captured);
        let cap_ir = Arc::clone(&captured);
        let cap_pr = Arc::clone(&captured);
        let cap_tpl = Arc::clone(&captured);

        let upstream = Router::new()
            .route(
                "/api/v1/veco/repo/alice/demo/-/forks",
                get(|| async {
                    Json(serde_json::json!([
                        {
                            "path": "bob/demo",
                            "default_branch": "main",
                            "description": "Bob's fork",
                            "private": false
                        }
                    ]))
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_patch);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "patches".into(), body));
                        Json(serde_json::json!({ "id": "p9", "number": 9 }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/branch-protections",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_bp);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "branch-protections".into(), body));
                        Json(serde_json::json!({ "ok": true }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/readiness",
                get(|| async {
                    Json(serde_json::json!({
                        "ready": false,
                        "items": [{ "key": "codeowners", "detail": "CODEOWNERS approval", "required": true, "passed": false }],
                        "require_codeowners": true,
                        "codeowners_satisfied": false,
                        "matched_codeowners": ["alice", "carol"],
                        "missing_codeowners": ["carol"]
                    }))
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/reviewers/suggest",
                get(|| async {
                    Json(serde_json::json!([
                        { "username": "carol", "commit_count": 3, "is_codeowner": true },
                        { "username": "dave", "commit_count": 5, "is_codeowner": false }
                    ]))
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/templates",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let cap = Arc::clone(&cap_tpl);
                    async move {
                        cap.lock()
                            .await
                            .push(("GET".into(), "templates".into(), serde_json::json!(q)));
                        Json(serde_json::json!({
                            "issue_templates": [{
                                "name": "Bug",
                                "about": "Report a bug",
                                "title": "bug: ",
                                "labels": ["bug"],
                                "body": "Steps to reproduce",
                                "path": ".veco/ISSUE_TEMPLATE/bug.md"
                            }],
                            "patch_templates": [{
                                "name": "Feature",
                                "about": "Feature PR",
                                "title": "feat: ",
                                "labels": ["enhancement"],
                                "body": "## Changes",
                                "path": ".veco/PATCH_TEMPLATE.md"
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/issues/react",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_ir);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "issues/react".into(), body));
                        Json(serde_json::json!({
                            "id": "i1",
                            "number": 1,
                            "title": "Sample issue",
                            "state": "open",
                            "author": "alice",
                            "created_at": "2026-04-01T00:00:00Z",
                            "reactions": { "+1": ["alice"] },
                            "comments": [{
                                "id": "c1",
                                "author": "bob",
                                "body": "hello",
                                "created_at": "2026-04-01T01:00:00Z",
                                "reactions": { "rocket": ["alice"] }
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/react",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_pr);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "patches/react".into(), body));
                        Json(serde_json::json!({
                            "id": "p1",
                            "number": 1,
                            "title": "Cross-fork PR",
                            "state": "open",
                            "author": "bob",
                            "head_branch": "feat/x",
                            "base_branch": "main",
                            "head_repo_path": "bob/demo",
                            "created_at": "2026-04-01T00:00:00Z",
                            "reactions": { "heart": ["alice"] }
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/lfs/locks",
                get(|| async {
                    Json(serde_json::json!({
                        "locks": [{
                            "id": "lk1",
                            "path": "assets/data.bin",
                            "locked_at": "2026-04-01T12:00:00Z",
                            "owner": { "name": "alice" }
                        }]
                    }))
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/rawlocks/-/lfs/locks",
                get(|| async {
                    Json(serde_json::json!([
                        {
                            "id": "lk2",
                            "path": "weights.safetensors",
                            "locked_at": "2026-04-02T00:00:00Z",
                            "owner": { "name": "bob" }
                        }
                    ]))
                }),
            )
            .route(
                "/alice/demo.git/info/lfs/objects/batch",
                post(|Json(body): Json<serde_json::Value>| async move {
                    let oid = body["objects"][0]["oid"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let size = body["objects"][0]["size"].as_u64().unwrap_or(0);
                    Json(serde_json::json!({
                        "transfer": "basic",
                        "objects": [{
                            "oid": oid,
                            "size": size,
                            "actions": {
                                "download": {
                                    "href": "https://lfs.example.invalid/objects/test-blob"
                                }
                            }
                        }]
                    }))
                }),
            )
            .route(
                "/alice/nolfs.git/info/lfs/objects/batch",
                post(|| async { (StatusCode::NOT_FOUND, "Git LFS backend not configured") }),
            );

        let up_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        let up_srv = tokio::spawn(async move {
            let _ = axum::serve(up_listener, upstream).await;
        });

        let host = Arc::new(BffHost {
            app_id: "halo-test".to_owned(),
            mode_is_fixture: true,
            http: reqwest::Client::new(),
            cache: BffCache::new(Duration::from_secs(60), 64),
            auth: Arc::new(MockAuth),
        });
        let plugin = VecoPlugin::new(VecoPluginConfig {
            socket_path: None,
            http_url: Some(format!("http://{up_addr}")),
            ..Default::default()
        });
        let router = plugin.router(host).unwrap();

        let bff_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bff_addr = bff_listener.local_addr().unwrap();
        let bff_srv = tokio::spawn(async move {
            let _ = axum::serve(bff_listener, router).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{bff_addr}");
        let repo_enc = "alice%2Fdemo";

        // 1. GET /forks
        let forks: Vec<GitRepoSummary> = client
            .get(format!("{base}/bff/v1/veco/repo/{repo_enc}/forks"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(forks.len(), 1);
        assert_eq!(forks[0].full_name, "bob/demo");

        // 2. POST /patches forwards head_repo
        let r_patch = client
            .post(format!("{base}/bff/v1/veco/repo/{repo_enc}/patches"))
            .header("x-test-user", "bob")
            .json(&serde_json::json!({
                "title": "From fork",
                "body": "desc",
                "head_branch": "feat/x",
                "base_branch": "main",
                "head_repo": "bob/demo",
                "labels": ["enhancement"],
                "draft": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_patch.status(), 200);

        // 3. POST /branch-protections forwards require_codeowners
        let r_bp = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/branch-protections"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({
                "branch_pattern": "main",
                "block_force_push": true,
                "require_approvals": 1,
                "require_ci": true,
                "require_signed_commits": false,
                "require_codeowners": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_bp.status(), 200);

        // 4. GET readiness & suggested-reviewers
        let readiness: PatchReadiness = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/patches/p1/readiness"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(readiness.require_codeowners);
        assert!(!readiness.codeowners_satisfied);
        assert_eq!(readiness.matched_codeowners, vec!["alice", "carol"]);
        assert_eq!(readiness.missing_codeowners, vec!["carol"]);

        let reviewers: Vec<ReviewerSuggestion> = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/patches/p1/suggested-reviewers"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reviewers.len(), 2);
        assert!(reviewers[0].is_codeowner);
        assert!(!reviewers[1].is_codeowner);

        // 5. GET /templates?ref=main
        let tpls: RepoTemplates = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/templates?ref=main"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(tpls.issue_templates.len(), 1);
        assert_eq!(tpls.patch_templates.len(), 1);
        assert_eq!(tpls.issue_templates[0].name, "Bug");

        // 6. POST /issues/{id}/react & /patches/{id}/react require auth
        let unauth_ir = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/issues/i1/react"
            ))
            .json(&serde_json::json!({ "emoji": "+1", "add": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_ir.status(), 401);

        let unauth_pr = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/patches/p1/react"
            ))
            .json(&serde_json::json!({ "emoji": "heart", "add": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_pr.status(), 401);

        let reacted_issue: GitIssue = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/issues/i1/react"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "comment_id": "c1", "emoji": "rocket", "add": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reacted_issue.reactions.get("+1").unwrap(), &vec!["alice"]);
        assert_eq!(
            reacted_issue.comments[0].reactions.get("rocket").unwrap(),
            &vec!["alice"]
        );

        let reacted_patch: GitPatch = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/patches/p1/react"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "emoji": "heart", "add": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reacted_patch.head_repo_path.as_deref(), Some("bob/demo"));
        assert_eq!(
            reacted_patch.reactions.get("heart").unwrap(),
            &vec!["alice"]
        );

        // 7. GET /lfs/locks parses both { "locks": [...] } and bare array
        let locks_obj: Vec<LfsLockInfo> = client
            .get(format!("{base}/bff/v1/veco/repo/{repo_enc}/lfs/locks"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(locks_obj.len(), 1);
        assert_eq!(locks_obj[0].owner, "alice");
        assert_eq!(locks_obj[0].path, "assets/data.bin");

        let locks_arr: Vec<LfsLockInfo> = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Frawlocks/lfs/locks"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(locks_arr.len(), 1);
        assert_eq!(locks_arr[0].owner, "bob");
        assert_eq!(locks_arr[0].path, "weights.safetensors");

        // 8. GET /lfs/download resolves LFS batch redirect, validates OID, and handles unconfigured backend
        let valid_oid = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";
        let no_redirect = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let lfs_dl = no_redirect
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/lfs/download?oid={valid_oid}&size=4096&name=model.bin"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(lfs_dl.status(), 307);
        assert_eq!(
            lfs_dl
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("https://lfs.example.invalid/objects/test-blob")
        );

        let bad_oid_dl = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/lfs/download?oid=not-a-sha&size=10"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_oid_dl.status(), 400);

        let nolfs_dl = client
            .get(format!(
                "{base}/bff/v1/veco/repo/alice%2Fnolfs/lfs/download?oid={valid_oid}&size=10"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(nolfs_dl.status(), 404);

        // 9. Invalid repo path rejected
        let bad_react = client
            .post(format!(
                "{base}/bff/v1/veco/repo/alice%2F..%2Fevil/issues/i1/react"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "emoji": "+1", "add": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_react.status(), 400);

        let log = captured.lock().await;
        assert!(
            log.iter()
                .any(|(m, k, v)| m == "POST" && k == "patches" && v["head_repo"] == "bob/demo")
        );
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST" && k == "branch-protections" && v["require_codeowners"] == true
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST"
                && k == "issues/react"
                && v["id"] == "i1"
                && v["comment_id"] == "c1"
                && v["emoji"] == "rocket"
                && v["add"] == true
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST"
                && k == "patches/react"
                && v["id"] == "p1"
                && v["emoji"] == "heart"
                && v["add"] == true
        }));
        assert!(
            log.iter()
                .any(|(m, k, v)| m == "GET" && k == "templates" && v["rev"] == "main")
        );

        bff_srv.abort();
        up_srv.abort();
    }

    #[test]
    fn parses_signed_tags_and_validates_attachment_segments() {
        let tags = parse_tags(serde_json::json!({
            "tags": [
                {
                    "name": "v1.2.0",
                    "tag_oid": "aaa111",
                    "target_commit_oid": "bbb222",
                    "is_annotated": true,
                    "message": "Release v1.2.0",
                    "tagger": "alice",
                    "signature": {
                        "verified": true,
                        "format": "pgp",
                        "signer": "alice",
                        "fingerprint": "DEADBEEF1234"
                    }
                },
                {
                    "name": "v1.1.0",
                    "is_annotated": true,
                    "signature": {
                        "verified": true,
                        "format": "ssh",
                        "signer": "bob",
                        "fingerprint": "SHA256:xyz"
                    }
                },
                {
                    "name": "v1.0.0",
                    "is_annotated": false
                }
            ]
        }));
        assert_eq!(tags.len(), 3);
        assert!(tags[0].verified);
        assert_eq!(tags[0].signature.as_ref().unwrap().kind, "pgp");
        assert!(tags[1].verified);
        assert_eq!(tags[1].signature.as_ref().unwrap().kind, "ssh");
        assert!(!tags[2].verified);
        assert!(tags[2].signature.is_none());

        assert!(validate_attachment_id("att-123_abc.1"));
        assert!(!validate_attachment_id(""));
        assert!(!validate_attachment_id(".."));
        assert!(!validate_attachment_id("a/b"));
        assert!(!validate_attachment_id("a..b"));

        assert!(validate_attachment_filename("screenshot 1.png"));
        assert!(!validate_attachment_filename(""));
        assert!(!validate_attachment_filename("."));
        assert!(!validate_attachment_filename(".."));
        assert!(!validate_attachment_filename("dir/file.png"));
        assert!(!validate_attachment_filename("a\\b.png"));
        assert!(!validate_attachment_filename("bad..name.png"));
        assert!(!validate_attachment_filename("bad\nname.png"));

        // Signature parsing distinguishes unsigned ("none") from failed verification
        assert!(
            parse_commit_signature(&serde_json::json!({
                "verified": false,
                "format": "none"
            }))
            .is_none()
        );
        let failed = parse_commit_signature(&serde_json::json!({
            "verified": false,
            "format": "pgp",
            "reason": "unknown key"
        }))
        .expect("failed PGP sig should parse");
        assert!(!failed.verified);
        assert_eq!(failed.status, "unverified");
        assert_eq!(failed.kind, "pgp");

        let disp_ascii = format_attachment_disposition("shot.png", true);
        assert_eq!(disp_ascii, "inline; filename=\"shot.png\"");
        let disp_utf8 = format_attachment_disposition("café.png", false);
        assert!(disp_utf8.starts_with("attachment; filename=\"caf_.png\"; filename*=UTF-8''"));
    }

    #[tokio::test]
    async fn phase4_routes_patch_revert_commit_ops_attachments_and_wiki_history() {
        use axum::extract::Query as AxumQuery;
        use halo_plugin::bff::{BffCache, BffHost, HostAuth};
        use std::collections::{BTreeSet, HashMap};
        use std::time::Duration;

        struct MockAuth;
        impl HostAuth for MockAuth {
            fn resolve_identity(&self, headers: &HeaderMap) -> Identity {
                let user = headers
                    .get("x-test-user")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                Identity {
                    user,
                    roles: BTreeSet::new(),
                }
            }
            fn check_same_origin(&self, _headers: &HeaderMap) -> BffResult<()> {
                Ok(())
            }
            fn verify_csrf(&self, _headers: &HeaderMap) -> bool {
                true
            }
        }

        let captured: Arc<tokio::sync::Mutex<Vec<(String, String, serde_json::Value)>>> =
            Arc::new(tokio::sync::Mutex::new(Vec::new()));

        let cap_pr = Arc::clone(&captured);
        let cap_cp = Arc::clone(&captured);
        let cap_cr = Arc::clone(&captured);
        let cap_att = Arc::clone(&captured);
        let cap_wh = Arc::clone(&captured);

        let upstream = Router::new()
            .route(
                "/api/v1/veco/repo/alice/demo/-/patches/revert",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_pr);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "patches/revert".into(), body));
                        Json(serde_json::json!({
                            "id": "p-revert-9",
                            "number": 9,
                            "title": "Revert \"Add feature\"",
                            "body": "Reverts patch #4",
                            "state": "open",
                            "author": "alice",
                            "head_branch": "revert-patch-4",
                            "base_branch": "main",
                            "created_at": "2026-04-02T00:00:00Z"
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/commit/cherry-pick",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_cp);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "commit/cherry-pick".into(), body));
                        Json(serde_json::json!({
                            "commit_oid": "111122223333444455556666777788889999aaaa",
                            "branch": "release/1.0",
                            "change_id": "kxyzz1234"
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/commit/revert",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_cr);
                    async move {
                        cap.lock()
                            .await
                            .push(("POST".into(), "commit/revert".into(), body));
                        Json(serde_json::json!({
                            "commit_oid": "bbbb22223333444455556666777788889999cccc",
                            "branch": "main",
                            "change_id": "mnpqr5678"
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/attachments",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_att);
                    async move {
                        let fname = body["filename"].as_str().unwrap_or("shot.png").to_owned();
                        let ct = body["content_type"]
                            .as_str()
                            .unwrap_or("application/octet-stream")
                            .to_owned();
                        cap.lock()
                            .await
                            .push(("POST".into(), "attachments".into(), body));
                        Json(serde_json::json!({
                            "id": "att_01",
                            "filename": fname,
                            "content_type": ct,
                            "size": 4,
                            "sha256": "deadbeef",
                            "url": "/api/v1/veco/repo/alice/demo/-/attachments/att_01/shot.png"
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/attachments/{id}/{filename}",
                get(|Path((id, filename)): Path<(String, String)>| async move {
                    let mut h = HeaderMap::new();
                    if filename.ends_with(".svg") {
                        h.insert(
                            axum_header::CONTENT_TYPE,
                            HeaderValue::from_static("image/svg+xml"),
                        );
                        h.insert(
                            axum_header::CONTENT_DISPOSITION,
                            HeaderValue::from_static("inline; filename=\"evil.svg\""),
                        );
                        return (StatusCode::OK, h, Bytes::from_static(b"<svg/>"));
                    }
                    if id == "att_pct" && filename == "100%20done.png" {
                        h.insert(
                            axum_header::CONTENT_TYPE,
                            HeaderValue::from_static("image/png"),
                        );
                        return (StatusCode::OK, h, Bytes::from_static(b"PCTOK"));
                    }
                    h.insert(
                        axum_header::CONTENT_TYPE,
                        HeaderValue::from_static("image/png"),
                    );
                    (StatusCode::OK, h, Bytes::from_static(b"\x89PNG"))
                }),
            )
            .route(
                "/api/v1/veco/repo/alice/demo/-/wiki/history",
                get(move |AxumQuery(q): AxumQuery<HashMap<String, String>>| {
                    let cap = Arc::clone(&cap_wh);
                    async move {
                        cap.lock().await.push((
                            "GET".into(),
                            "wiki/history".into(),
                            serde_json::json!(q),
                        ));
                        let has_commit = q.get("commit").cloned();
                        let diff = has_commit.map(|oid| {
                            serde_json::json!({
                                "oid": oid,
                                "subject": "docs: update guide",
                                "files": [{
                                    "path": "guide/setup.md",
                                    "status": "modified",
                                    "additions": 3,
                                    "deletions": 1,
                                    "patch": "@@ -1 +1,3 @@\n-old\n+new\n+more"
                                }]
                            })
                        });
                        Json(serde_json::json!({
                            "slug": q.get("slug").cloned().unwrap_or_default(),
                            "commits": [{
                                "oid": "aaaa1111bbbb2222",
                                "short_oid": "aaaa111",
                                "subject": "docs: update guide",
                                "author_name": "alice",
                                "authored_at": "2026-04-02T12:00:00Z"
                            }],
                            "diff": diff
                        }))
                    }
                }),
            );

        let up_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        let up_srv = tokio::spawn(async move {
            let _ = axum::serve(up_listener, upstream).await;
        });

        let host = Arc::new(BffHost {
            app_id: "halo-test".to_owned(),
            mode_is_fixture: true,
            http: reqwest::Client::new(),
            cache: BffCache::new(Duration::from_secs(60), 64),
            auth: Arc::new(MockAuth),
        });
        let plugin = VecoPlugin::new(VecoPluginConfig {
            socket_path: None,
            http_url: Some(format!("http://{up_addr}")),
            ..Default::default()
        });
        let router = plugin.router(host).unwrap();

        let bff_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bff_addr = bff_listener.local_addr().unwrap();
        let bff_srv = tokio::spawn(async move {
            let _ = axum::serve(bff_listener, router).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{bff_addr}");
        let repo_enc = "alice%2Fdemo";

        // 1. Auth guards on all Phase 4 mutation endpoints
        for (path, body) in [
            (
                format!("{base}/bff/v1/veco/repo/{repo_enc}/patches/p4/revert"),
                serde_json::json!({}),
            ),
            (
                format!("{base}/bff/v1/veco/repo/{repo_enc}/commit/cherry-pick"),
                serde_json::json!({ "rev": "abc123", "target_branch": "main" }),
            ),
            (
                format!("{base}/bff/v1/veco/repo/{repo_enc}/commit/revert"),
                serde_json::json!({ "rev": "abc123", "target_branch": "main" }),
            ),
            (
                format!("{base}/bff/v1/veco/repo/{repo_enc}/attachments"),
                serde_json::json!({ "filename": "shot.png", "content_base64": "iVBORw==" }),
            ),
        ] {
            let res = client.post(&path).json(&body).send().await.unwrap();
            assert_eq!(res.status(), 401, "expected 401 for {path}");
        }

        // 2. POST /patches/{id}/revert
        let reverted_patch: GitPatch = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/patches/p4/revert"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "title": "Revert custom", "draft": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reverted_patch.number, 9);
        assert_eq!(reverted_patch.id, "p-revert-9");

        // 3. POST /commit/cherry-pick & /commit/revert
        let cp: CommitOpResult = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/commit/cherry-pick"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({
                "rev": "deadbeef",
                "target_branch": "release/1.0",
                "message": "backport fix"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cp.branch, "release/1.0");
        assert_eq!(cp.change_id.as_deref(), Some("kxyzz1234"));

        let cr: CommitOpResult = client
            .post(format!("{base}/bff/v1/veco/repo/{repo_enc}/commit/revert"))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({
                "rev": "deadbeef",
                "target_branch": "main"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cr.branch, "main");
        assert_eq!(cr.change_id.as_deref(), Some("mnpqr5678"));

        // Invalid commit op payload rejected
        let bad_cp = client
            .post(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/commit/cherry-pick"
            ))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({ "rev": "", "target_branch": "main" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_cp.status(), 400);

        // 4. POST /attachments rewrites url to Halo BFF path
        let att: AttachmentMeta = client
            .post(format!("{base}/bff/v1/veco/repo/{repo_enc}/attachments"))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({
                "filename": "shot.png",
                "content_base64": "iVBORw==",
                "content_type": "image/png"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(att.id, "att_01");
        assert_eq!(
            att.url,
            "/bff/v1/veco/repo/alice%2Fdemo/attachments/att_01/shot.png"
        );

        // Unsafe active MIME type on upload is downgraded to application/octet-stream
        let svg_att: AttachmentMeta = client
            .post(format!("{base}/bff/v1/veco/repo/{repo_enc}/attachments"))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({
                "filename": "evil.svg",
                "content_base64": "PHN2Zy8+",
                "content_type": "image/svg+xml"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(svg_att.content_type, "application/octet-stream");

        // Oversized base64 payload (> 14 MiB) is rejected with 413
        let oversized = client
            .post(format!("{base}/bff/v1/veco/repo/{repo_enc}/attachments"))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({
                "filename": "huge.bin",
                "content_base64": "A".repeat(14 * 1024 * 1024 + 4)
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(oversized.status(), 413);

        let bad_att_post = client
            .post(format!("{base}/bff/v1/veco/repo/{repo_enc}/attachments"))
            .header("x-test-user", "alice")
            .json(&serde_json::json!({
                "filename": "../evil.png",
                "content_base64": "iVBORw=="
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_att_post.status(), 400);

        // 5. GET /attachments/{id}/{filename} enforces safe MIME, CSP, nosniff, no-store & rejects traversal
        let att_get = client
            .get(format!("{base}{}", att.url))
            .send()
            .await
            .unwrap();
        assert_eq!(att_get.status(), 200);
        assert_eq!(
            att_get
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("image/png")
        );
        assert_eq!(
            att_get
                .headers()
                .get(reqwest::header::CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok()),
            Some("inline; filename=\"shot.png\"")
        );
        assert_eq!(
            att_get
                .headers()
                .get(reqwest::header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; sandbox")
        );
        assert_eq!(
            att_get
                .headers()
                .get(reqwest::header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            att_get
                .headers()
                .get(reqwest::header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("private, no-store")
        );
        assert_eq!(att_get.bytes().await.unwrap().as_ref(), b"\x89PNG");

        // SVG is forced to attachment + application/octet-stream
        let svg_get = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/attachments/att_01/evil.svg"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(svg_get.status(), 200);
        assert_eq!(
            svg_get
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/octet-stream")
        );
        assert_eq!(
            svg_get
                .headers()
                .get(reqwest::header::CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok()),
            Some("attachment; filename=\"evil.svg\"")
        );

        // Non-ASCII filename emits valid ASCII fallback + RFC 5987 filename*
        let utf8_get = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/attachments/att_01/caf%C3%A9.png"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(utf8_get.status(), 200);
        let utf8_cd = utf8_get
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .unwrap();
        assert!(utf8_cd.starts_with("inline; filename=\"caf_.png\"; filename*=UTF-8''"));

        // Percent-encoded literal %20 in filename is not double-decoded
        let pct_get = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/attachments/att_pct/100%2520done.png"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(pct_get.status(), 200);
        assert_eq!(pct_get.bytes().await.unwrap().as_ref(), b"PCTOK");

        let bad_att_get = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/attachments/..%2Fbad/shot.png"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_att_get.status(), 400);

        // 6. GET /wiki/history forwards slug, limit, commit and parses diff
        let wh: WikiHistoryResponse = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/wiki/history?slug=guide%2Fsetup&limit=10&commit=aaaa1111bbbb2222"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(wh.slug, "guide/setup");
        assert_eq!(wh.commits.len(), 1);
        assert_eq!(wh.commits[0].short_oid, "aaaa111");
        let diff = wh.diff.expect("wiki diff should be present");
        assert_eq!(diff.files.len(), 1);
        assert_eq!(diff.files[0].path, "guide/setup.md");

        let bad_wh = client
            .get(format!(
                "{base}/bff/v1/veco/repo/{repo_enc}/wiki/history?slug=..%2Fsecret"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_wh.status(), 400);

        let log = captured.lock().await;
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST"
                && k == "patches/revert"
                && v["id"] == "p4"
                && v["title"] == "Revert custom"
                && v["draft"] == true
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST"
                && k == "commit/cherry-pick"
                && v["rev"] == "deadbeef"
                && v["target_branch"] == "release/1.0"
                && v["message"] == "backport fix"
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST"
                && k == "commit/revert"
                && v["rev"] == "deadbeef"
                && v["target_branch"] == "main"
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "POST"
                && k == "attachments"
                && v["filename"] == "shot.png"
                && v["content_base64"] == "iVBORw=="
        }));
        assert!(log.iter().any(|(m, k, v)| {
            m == "GET"
                && k == "wiki/history"
                && v["slug"] == "guide/setup"
                && v["limit"] == "10"
                && v["commit"] == "aaaa1111bbbb2222"
        }));

        bff_srv.abort();
        up_srv.abort();
    }
}

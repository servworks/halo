//! Pure Rust state store for the `veco` forge plugin with full repo, collab, and settings actions.

use crate::protocol::{
    AclAuditEntry, AclAuditFilter, AclCheckDecision, AclCheckReq, AclPolicyResponse,
    AddDeployKeyReq, AddGpgKeyReq, AddWebhookReq, AttachmentMeta, BlameLine, BookSearchHit,
    BranchInfo, BranchProtectionReq, CancelCiRunReq, CastRunSummary, CollaboratorReq,
    CommentIssueReq, CommitOpReq, CommitOpResult, CompareResult, CreateBranchReq, CreateFolderReq,
    CreateIssueReq, CreateLabelReq, CreateMilestoneReq, CreateOrgReq, CreatePatReq, CreatePatchReq,
    CreateReleaseLinkReq, CreateReleaseReq, CreateRepoReq, CreateTagReq, CreateTeamReq,
    CreateUserReq, CreatedPat, DailyCount, DeleteFileReq, DoctorReport, EditCommentReq,
    EditIssueReq, EditPatchReq, EditReleaseReq, EvologReport, ForkRepoReq, GitCommitItem, GitIssue,
    GitPatch, GitRelease, GitRepoSummary, GlobalIssueItem, GlobalPatchItem, GraphCommitItem,
    InterdiffResult, ItemIdReq, JjFileConflict, JjOpEntry, JjUndoReport, JjUndoReq, LabelItemReq,
    LfsLockInfo, MarkdownPreviewReq, MarkdownPreviewResp, MergePatchReq, MirrorLink,
    MirrorNamespaceReq, MirrorProbeResult, MoveRepoReq, OrgMemberReq, PatchMergeability,
    PatchReadiness, ProbeMirrorReq, RadicleConnectPeerReq, RadicleDelegateReq,
    RadicleExternalBlobView, RadicleExternalRepoDetail, RadicleExternalTreeEntry,
    RadicleFetchExternalReq, RadicleFollowPeerReq, RadicleImportExternalReq, RadicleNodeDetails,
    RadiclePeerNidReq, RadicleProposalActionReq, RadicleReconcileReq, RadicleRepoState,
    RadicleSeedExternalReq, RadicleThresholdReq, ReactReq, RenameFolderReq, ReplayWebhookReq,
    RepoBlobView, RepoBook, RepoBookChapter, RepoEcosystemView, RepoPulse, RepoSettingsView,
    RepoTab, RepoTemplates, RepoTreeView, RestoreTrashReq, RevertPatchReq, ReviewPatchReq,
    ReviewerSuggestion, SaveFileReq, SaveMirrorReq, SaveWikiReq, SearchHit, SearchOptions,
    SetLockReq, SetMilestoneReq, SetPinReq, SetRadicleReq, SetStateReq, StackMergeReport,
    StackMergeReq, StackRestackReport, StackRestackReq, StackSyncReq, SymbolItem, TagInfo,
    TeamMemberReq, ToggleBoolReq, TrackerSearchOptions, TransferIssueReq, TreemapResponse,
    TriggerCiReq, TrustHostkeyReq, UpdateAclPolicyReq, UpdateIssueMetaReq, UpdateOrgReq,
    UpdatePatchBranchReq, UpdatePatchReq, UpdateRepoReq, UpdateUserProfileReq, UploadAttachmentReq,
    VecoOverview, WebhookDelivery, WikiHistoryResponse, WikiPage,
};
use halo_core::{
    HaloTransport, HaloTransportExt,
    format::{validate_namespace_path, validate_segment, validate_slug},
};
use halo_protocol::{
    ActionResult, UiError,
    routes::{encode_repo_id, encode_segment},
};

#[derive(Debug, Clone, Default, PartialEq)]
pub enum LoadState<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Error(UiError),
}

impl<T> LoadState<T> {
    pub fn data(&self) -> Option<&T> {
        match self {
            Self::Ready(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct VecoStore {
    pub overview: LoadState<VecoOverview>,
    pub repo_filter: String,
    pub active_repo: Option<GitRepoSummary>,
    pub active_ref: Option<String>,
    pub active_tab: RepoTab,
    pub tree: LoadState<RepoTreeView>,
    pub root_entries: Vec<crate::protocol::TreeEntry>,
    pub all_files: Vec<String>,
    pub blob: Option<RepoBlobView>,
    pub pending_line: Option<usize>,
    pub commits: LoadState<Vec<GitCommitItem>>,
    pub graph: LoadState<Vec<GraphCommitItem>>,
    pub graph_revset: String,
    pub treemap: LoadState<TreemapResponse>,
    pub pulse: LoadState<RepoPulse>,
    pub ecosystem: LoadState<RepoEcosystemView>,
    pub global_heatmap: LoadState<Vec<DailyCount>>,
    pub commits_path_filter: Option<String>,
    pub commits_has_more: bool,
    pub active_commit: Option<GitCommitItem>,
    pub blame: Option<Vec<BlameLine>>,
    pub branches_info: LoadState<Vec<BranchInfo>>,
    pub tags_info: LoadState<Vec<TagInfo>>,
    pub compare: LoadState<CompareResult>,
    pub compare_base: String,
    pub compare_head: String,
    pub issues: LoadState<Vec<GitIssue>>,
    pub active_issue_num: Option<u64>,
    pub patches: LoadState<Vec<GitPatch>>,
    pub active_patch_num: Option<u64>,
    pub patch_mergeability: Option<PatchMergeability>,
    pub patch_diff: LoadState<CompareResult>,
    pub interdiff: LoadState<InterdiffResult>,
    pub ci_runs: LoadState<Vec<CastRunSummary>>,
    pub releases: LoadState<Vec<GitRelease>>,
    pub wiki: LoadState<Vec<WikiPage>>,
    pub book: Option<RepoBook>,
    pub book_chapter: Option<RepoBookChapter>,
    pub book_search_hits: Vec<BookSearchHit>,
    pub mirrors: LoadState<Vec<MirrorLink>>,
    pub last_probe: Option<MirrorProbeResult>,
    pub radicle: LoadState<RadicleRepoState>,
    pub radicle_node: LoadState<RadicleNodeDetails>,
    pub radicle_external_repo: LoadState<RadicleExternalRepoDetail>,
    pub settings: LoadState<RepoSettingsView>,
    pub webhook_deliveries: LoadState<Vec<WebhookDelivery>>,
    pub search_query: String,
    pub search_hits: LoadState<Vec<SearchHit>>,
    pub search_issue_hits: LoadState<Vec<GlobalIssueItem>>,
    pub search_patch_hits: LoadState<Vec<GlobalPatchItem>>,
    pub acl_audit: LoadState<Vec<AclAuditEntry>>,
    pub acl_audit_filter: AclAuditFilter,
    pub acl_policy: LoadState<AclPolicyResponse>,
    pub acl_decision: Option<AclCheckDecision>,
    pub doctor: LoadState<DoctorReport>,
    pub last_pat: Option<CreatedPat>,
}

impl VecoStore {
    pub fn filtered_repos(&self) -> Vec<&GitRepoSummary> {
        let Some(ov) = self.overview.data() else {
            return Vec::new();
        };
        let q = self.repo_filter.trim().to_ascii_lowercase();
        ov.repos
            .iter()
            .filter(|r| {
                q.is_empty()
                    || r.full_name.to_ascii_lowercase().contains(&q)
                    || r.description.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    pub async fn load_overview<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if !matches!(self.overview, LoadState::Ready(_)) {
            self.overview = LoadState::Loading;
        }
        match api.get_json::<VecoOverview>("/bff/v1/veco/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => {
                if !matches!(self.overview, LoadState::Ready(_)) {
                    self.overview = LoadState::Error(err);
                }
            }
        }
    }

    /// Prepares store state synchronously for instant optimistic repo switching before network finishes.
    pub fn prepare_open_repo(&mut self, full_name: &str, tab: RepoTab) -> bool {
        if !validate_namespace_path(full_name) {
            self.tree = LoadState::Error(UiError::bad_request("invalid repository path"));
            return false;
        }
        let switching_repo = self
            .active_repo
            .as_ref()
            .is_none_or(|r| r.full_name != full_name);
        self.active_tab = tab;
        self.blob = None;
        self.blame = None;
        self.active_commit = None;
        if switching_repo {
            self.active_issue_num = None;
            self.active_patch_num = None;
            self.pending_line = None;
            self.commits_path_filter = None;
            self.commits_has_more = false;
            self.root_entries.clear();
            self.all_files.clear();
            self.tree = LoadState::Loading;
            self.commits = LoadState::Idle;
            self.graph = LoadState::Idle;
            self.graph_revset.clear();
            self.treemap = LoadState::Idle;
            self.pulse = LoadState::Idle;
            self.ecosystem = LoadState::Idle;
            self.branches_info = LoadState::Idle;
            self.tags_info = LoadState::Idle;
            self.compare = LoadState::Idle;
            self.compare_base.clear();
            self.compare_head.clear();
            self.issues = LoadState::Idle;
            self.patches = LoadState::Idle;
            self.patch_mergeability = None;
            self.patch_diff = LoadState::Idle;
            self.interdiff = LoadState::Idle;
            self.ci_runs = LoadState::Idle;
            self.releases = LoadState::Idle;
            self.wiki = LoadState::Idle;
            self.book = None;
            self.book_chapter = None;
            self.book_search_hits.clear();
            self.mirrors = LoadState::Idle;
            self.radicle = LoadState::Idle;
            self.settings = LoadState::Idle;
            self.webhook_deliveries = LoadState::Idle;
            if let Some(ov_repo) = self
                .overview
                .data()
                .and_then(|ov| ov.repos.iter().find(|r| r.full_name == full_name))
                .cloned()
            {
                if !ov_repo.default_branch.is_empty() {
                    self.active_ref = Some(ov_repo.default_branch.clone());
                } else {
                    self.active_ref = None;
                }
                self.active_repo = Some(ov_repo);
            } else {
                self.active_ref = None;
            }
        }
        true
    }

    /// Lazily loads the repository file list for Go-to-file autocomplete.
    pub async fn load_all_files<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
    ) {
        let encoded = encode_repo_id(repo);
        let mut f_url = format!("/bff/v1/veco/repo/{encoded}/files");
        if let Some(r) = git_ref {
            f_url.push_str("?ref=");
            f_url.push_str(&encode_segment(r));
        }
        if let Ok(files) = api.get_json::<Vec<String>>(&f_url).await {
            self.all_files = files;
        }
    }

    /// Opens a repository by loading its summary and active tab concurrently when possible.
    pub async fn open_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        full_name: String,
        tab: RepoTab,
    ) {
        if !self.prepare_open_repo(&full_name, tab) {
            return;
        }
        let url = format!("/bff/v1/veco/repo/{}/summary", encode_repo_id(&full_name));
        if self
            .active_repo
            .as_ref()
            .is_some_and(|r| r.full_name == full_name)
            && self.active_ref.is_some()
        {
            let mut tab_copy = self.clone();
            let (sum_res, ()) = futures_util::future::join(
                api.get_json::<GitRepoSummary>(&url),
                tab_copy.load_active_tab(api),
            )
            .await;
            *self = tab_copy;
            match sum_res {
                Ok(summary) => {
                    let branch_changed = self.active_ref.as_deref()
                        != Some(summary.default_branch.as_str())
                        && !summary.default_branch.is_empty();
                    self.active_repo = Some(summary.clone());
                    if branch_changed && matches!(self.tree, LoadState::Error(_)) {
                        self.active_ref = Some(summary.default_branch);
                        self.load_active_tab(api).await;
                    }
                }
                Err(err) => {
                    if !matches!(self.tree, LoadState::Ready(_)) {
                        self.tree = LoadState::Error(err);
                    }
                }
            }
            return;
        }
        match api.get_json::<GitRepoSummary>(&url).await {
            Ok(summary) => {
                if self.active_ref.is_none()
                    || self
                        .active_repo
                        .as_ref()
                        .is_none_or(|r| r.full_name != full_name)
                {
                    self.active_ref = Some(summary.default_branch.clone());
                }
                self.active_repo = Some(summary);
                self.load_active_tab(api).await;
            }
            Err(err) => self.tree = LoadState::Error(err),
        }
    }

    pub async fn open_repo_issue<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        full_name: String,
        issue_num: u64,
    ) {
        self.open_repo(api, full_name, RepoTab::Issues).await;
        self.active_issue_num = Some(issue_num);
    }

    pub async fn open_repo_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        full_name: String,
        patch_num: u64,
    ) {
        self.open_repo(api, full_name, RepoTab::Patches).await;
        self.active_patch_num = Some(patch_num);
    }

    pub async fn reload_active_summary<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        let Some(repo) = self.active_repo.as_ref().map(|r| r.full_name.clone()) else {
            return;
        };
        let url = format!("/bff/v1/veco/repo/{}/summary", encode_repo_id(&repo));
        if let Ok(summary) = api.get_json::<GitRepoSummary>(&url).await {
            self.active_repo = Some(summary);
        }
    }

    pub async fn switch_ref<T: HaloTransport + ?Sized>(&mut self, api: &T, new_ref: String) {
        self.active_ref = Some(new_ref);
        self.blob = None;
        self.blame = None;
        self.active_commit = None;
        self.all_files.clear();
        self.load_active_tab(api).await;
    }

    pub async fn load_active_tab<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        let Some(repo) = self.active_repo.as_ref().map(|r| r.full_name.clone()) else {
            return;
        };
        let git_ref = self.active_ref.clone();
        let encoded = encode_repo_id(&repo);
        match self.active_tab {
            RepoTab::Code | RepoTab::Search => {
                if !matches!(self.tree, LoadState::Ready(_)) {
                    self.tree = LoadState::Loading;
                }
                let mut c_url = format!("/bff/v1/veco/repo/{encoded}/commits");
                let mut e_url = format!("/bff/v1/veco/repo/{encoded}/ecosystem");
                if let Some(r) = &git_ref {
                    c_url.push_str("?ref=");
                    c_url.push_str(&encode_segment(r));
                    e_url.push_str("?ref=");
                    e_url.push_str(&encode_segment(r));
                }
                let r_url = format!("/bff/v1/veco/repo/{encoded}/releases");
                let (tree_res, commits_res, rels_res, eco_res) = futures_util::future::join4(
                    self.fetch_tree(api, &repo, git_ref.as_deref(), ""),
                    api.get_json::<Vec<GitCommitItem>>(&c_url),
                    api.get_json::<Vec<GitRelease>>(&r_url),
                    api.get_json::<RepoEcosystemView>(&e_url),
                )
                .await;
                match tree_res {
                    Ok(t) => {
                        self.root_entries = t.entries.clone();
                        self.tree = LoadState::Ready(t);
                    }
                    Err(e) => self.tree = LoadState::Error(e),
                }
                if let Ok(c) = commits_res {
                    self.commits = LoadState::Ready(c);
                }
                if let Ok(rels) = rels_res {
                    self.releases = LoadState::Ready(rels);
                }
                if let Ok(eco) = eco_res {
                    self.ecosystem = LoadState::Ready(eco);
                }
            }
            RepoTab::Graph => {
                let rs = self.graph_revset.clone();
                let target_ref = if rs.trim().is_empty() {
                    git_ref.as_deref()
                } else {
                    Some("all")
                };
                self.load_graph(api, &repo, target_ref, Some(&rs)).await;
            }
            RepoTab::Treemap => {
                self.load_treemap(api, &repo, git_ref.as_deref()).await;
            }
            RepoTab::Commits | RepoTab::Branches | RepoTab::Compare | RepoTab::Activity => {
                if !matches!(self.commits, LoadState::Ready(_)) {
                    self.commits = LoadState::Loading;
                }
                let mut url = format!("/bff/v1/veco/repo/{encoded}/commits?limit=50");
                if let Some(r) = &git_ref {
                    url.push_str("&ref=");
                    url.push_str(&encode_segment(r));
                }
                if self.active_tab == RepoTab::Commits
                    && let Some(fp) = self.commits_path_filter.as_deref()
                    && !fp.is_empty()
                {
                    url.push_str("&path=");
                    url.push_str(&encode_segment(fp));
                }
                if self.active_tab == RepoTab::Branches {
                    if !matches!(self.branches_info, LoadState::Ready(_)) {
                        self.branches_info = LoadState::Loading;
                    }
                    let b_url = format!("/bff/v1/veco/repo/{encoded}/branches");
                    let (c_res, b_res) = futures_util::future::join(
                        api.get_json::<Vec<GitCommitItem>>(&url),
                        api.get_json::<Vec<BranchInfo>>(&b_url),
                    )
                    .await;
                    match c_res {
                        Ok(c) => {
                            self.commits_has_more = c.len() >= 50;
                            self.commits = LoadState::Ready(c);
                        }
                        Err(e) => self.commits = LoadState::Error(e),
                    }
                    match b_res {
                        Ok(b) => self.branches_info = LoadState::Ready(b),
                        Err(e) => self.branches_info = LoadState::Error(e),
                    }
                } else if self.active_tab == RepoTab::Activity {
                    let i_url = format!("/bff/v1/veco/repo/{encoded}/issues");
                    let p_url = format!("/bff/v1/veco/repo/{encoded}/patches");
                    let r_url = format!("/bff/v1/veco/repo/{encoded}/releases");
                    let mut pulse_url = format!("/bff/v1/veco/repo/{encoded}/pulse?days=365");
                    if let Some(r) = &git_ref {
                        pulse_url.push_str("&ref=");
                        pulse_url.push_str(&encode_segment(r));
                    }
                    let (c_res, i_res, p_res, r_res, pulse_res) = futures_util::future::join5(
                        api.get_json::<Vec<GitCommitItem>>(&url),
                        api.get_json::<Vec<GitIssue>>(&i_url),
                        api.get_json::<Vec<GitPatch>>(&p_url),
                        api.get_json::<Vec<GitRelease>>(&r_url),
                        api.get_json::<RepoPulse>(&pulse_url),
                    )
                    .await;
                    match c_res {
                        Ok(c) => {
                            self.commits_has_more = c.len() >= 50;
                            self.commits = LoadState::Ready(c);
                        }
                        Err(e) => self.commits = LoadState::Error(e),
                    }
                    if let Ok(i) = i_res {
                        self.issues = LoadState::Ready(i);
                    }
                    if let Ok(p) = p_res {
                        self.patches = LoadState::Ready(p);
                    }
                    if let Ok(r) = r_res {
                        self.releases = LoadState::Ready(r);
                    }
                    if let Ok(pu) = pulse_res {
                        self.pulse = LoadState::Ready(pu);
                    }
                } else {
                    match api.get_json::<Vec<GitCommitItem>>(&url).await {
                        Ok(c) => {
                            self.commits_has_more = c.len() >= 50;
                            self.commits = LoadState::Ready(c);
                        }
                        Err(e) => self.commits = LoadState::Error(e),
                    }
                }
            }
            RepoTab::Issues => {
                if !matches!(self.issues, LoadState::Ready(_)) {
                    self.issues = LoadState::Loading;
                }
                let url = format!("/bff/v1/veco/repo/{encoded}/issues");
                match api.get_json::<Vec<GitIssue>>(&url).await {
                    Ok(i) => self.issues = LoadState::Ready(i),
                    Err(e) => self.issues = LoadState::Error(e),
                }
            }
            RepoTab::Patches => {
                if !matches!(self.patches, LoadState::Ready(_)) {
                    self.patches = LoadState::Loading;
                }
                let url = format!("/bff/v1/veco/repo/{encoded}/patches");
                match api.get_json::<Vec<GitPatch>>(&url).await {
                    Ok(p) => self.patches = LoadState::Ready(p),
                    Err(e) => self.patches = LoadState::Error(e),
                }
            }
            RepoTab::Releases | RepoTab::Tags => {
                if !matches!(self.releases, LoadState::Ready(_)) {
                    self.releases = LoadState::Loading;
                }
                let url = format!("/bff/v1/veco/repo/{encoded}/releases");
                if self.active_tab == RepoTab::Tags {
                    if !matches!(self.tags_info, LoadState::Ready(_)) {
                        self.tags_info = LoadState::Loading;
                    }
                    let t_url = format!("/bff/v1/veco/repo/{encoded}/tags");
                    let (r_res, t_res) = futures_util::future::join(
                        api.get_json::<Vec<GitRelease>>(&url),
                        api.get_json::<Vec<TagInfo>>(&t_url),
                    )
                    .await;
                    match r_res {
                        Ok(r) => self.releases = LoadState::Ready(r),
                        Err(e) => self.releases = LoadState::Error(e),
                    }
                    match t_res {
                        Ok(t) => self.tags_info = LoadState::Ready(t),
                        Err(e) => self.tags_info = LoadState::Error(e),
                    }
                } else {
                    match api.get_json::<Vec<GitRelease>>(&url).await {
                        Ok(r) => self.releases = LoadState::Ready(r),
                        Err(e) => self.releases = LoadState::Error(e),
                    }
                }
            }
            RepoTab::Wiki => {
                if !matches!(self.wiki, LoadState::Ready(_)) {
                    self.wiki = LoadState::Loading;
                }
                let url = format!("/bff/v1/veco/repo/{encoded}/wiki");
                let mut book_url = format!("/bff/v1/veco/repo/{encoded}/book");
                if let Some(r) = &git_ref {
                    book_url.push_str("?ref=");
                    book_url.push_str(&encode_segment(r));
                }
                let (w_res, book_res) = futures_util::future::join(
                    api.get_json::<Vec<WikiPage>>(&url),
                    api.get_json::<Option<RepoBook>>(&book_url),
                )
                .await;
                match w_res {
                    Ok(w) => self.wiki = LoadState::Ready(w),
                    Err(e) => self.wiki = LoadState::Error(e),
                }
                if let Ok(book_opt) = book_res {
                    let first_slug = book_opt
                        .as_ref()
                        .and_then(|b| b.flat.first())
                        .map(|e| e.slug.clone());
                    let cur_slug = self.book_chapter.as_ref().map(|c| c.slug.clone());
                    self.book = book_opt;
                    let target_slug = cur_slug.or(first_slug);
                    if let Some(slug) = target_slug {
                        let _ = self
                            .load_book_chapter(api, &repo, git_ref.as_deref(), &slug)
                            .await;
                    }
                }
            }
            RepoTab::Mirrors => {
                if !matches!(self.mirrors, LoadState::Ready(_)) {
                    self.mirrors = LoadState::Loading;
                }
                let url = format!("/bff/v1/veco/repo/{encoded}/mirrors");
                match api.get_json::<Vec<MirrorLink>>(&url).await {
                    Ok(m) => self.mirrors = LoadState::Ready(m),
                    Err(e) => self.mirrors = LoadState::Error(e),
                }
            }
            RepoTab::Radicle => {
                if !matches!(self.radicle, LoadState::Ready(_)) {
                    self.radicle = LoadState::Loading;
                }
                let url = format!("/bff/v1/veco/repo/{encoded}/radicle");
                match api.get_json::<RadicleRepoState>(&url).await {
                    Ok(r) => self.radicle = LoadState::Ready(r),
                    Err(e) => self.radicle = LoadState::Error(e),
                }
            }
            RepoTab::Settings => {
                if !matches!(self.settings, LoadState::Ready(_)) {
                    self.settings = LoadState::Loading;
                }
                let url = format!("/bff/v1/veco/repo/{encoded}/settings");
                let d_url = format!("/bff/v1/veco/repo/{encoded}/webhooks/deliveries?limit=50");
                let (s_res, d_res) = futures_util::future::join(
                    api.get_json::<RepoSettingsView>(&url),
                    api.get_json::<Vec<WebhookDelivery>>(&d_url),
                )
                .await;
                match s_res {
                    Ok(s) => {
                        self.mirrors = LoadState::Ready(s.mirrors.clone());
                        self.radicle = LoadState::Ready(s.radicle.clone());
                        self.settings = LoadState::Ready(s);
                    }
                    Err(e) => self.settings = LoadState::Error(e),
                }
                if let Ok(dels) = d_res {
                    self.webhook_deliveries = LoadState::Ready(dels);
                }
            }
        }
    }

    pub async fn load_book_chapter<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        slug: &str,
    ) -> Result<RepoBookChapter, UiError> {
        let mut url = format!(
            "/bff/v1/veco/repo/{}/book/chapter?slug={}",
            encode_repo_id(repo),
            encode_segment(slug)
        );
        if let Some(r) = git_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        let ch: RepoBookChapter = api.get_json(&url).await?;
        self.book_chapter = Some(ch.clone());
        Ok(ch)
    }

    pub async fn search_book<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        query: &str,
    ) {
        let q = query.trim();
        if q.len() < 2 {
            self.book_search_hits.clear();
            return;
        }
        let mut url = format!(
            "/bff/v1/veco/repo/{}/book/search?q={}",
            encode_repo_id(repo),
            encode_segment(q)
        );
        if let Some(r) = git_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        if let Ok(hits) = api.get_json::<Vec<BookSearchHit>>(&url).await {
            self.book_search_hits = hits;
        }
    }

    pub async fn preview_markdown<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        req: &MarkdownPreviewReq,
    ) -> Result<MarkdownPreviewResp, UiError> {
        api.post_json("/bff/v1/veco/markdown/preview", req).await
    }

    pub async fn fetch_graph<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        revset: Option<&str>,
    ) -> Result<Vec<GraphCommitItem>, UiError> {
        let mut url = format!("/bff/v1/veco/repo/{}/graph?limit=120", encode_repo_id(repo));
        let rs_clean = revset.map(str::trim).filter(|s| !s.is_empty());
        let effective_ref = if rs_clean.is_some() {
            Some("all")
        } else {
            git_ref.map(str::trim).filter(|s| !s.is_empty())
        };
        if let Some(r) = effective_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        if let Some(rs) = rs_clean {
            url.push_str("&revset=");
            url.push_str(&encode_segment(rs));
        }
        api.get_json::<Vec<GraphCommitItem>>(&url).await
    }

    pub async fn load_graph<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        revset: Option<&str>,
    ) {
        if !matches!(self.graph, LoadState::Ready(_)) {
            self.graph = LoadState::Loading;
        }
        let rs_clean = revset.map(str::trim).filter(|s| !s.is_empty());
        if let Some(rs) = rs_clean {
            self.graph_revset = rs.to_owned();
        } else {
            self.graph_revset.clear();
        }
        match Self::fetch_graph(api, repo, git_ref, rs_clean).await {
            Ok(g) => self.graph = LoadState::Ready(g),
            Err(e) => self.graph = LoadState::Error(e),
        }
    }

    pub async fn fetch_symbols<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        path: &str,
    ) -> Vec<SymbolItem> {
        let mut url = format!(
            "/bff/v1/veco/repo/{}/symbols?path={}",
            encode_repo_id(repo),
            encode_segment(path)
        );
        if let Some(r) = git_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        api.get_json(&url).await.unwrap_or_default()
    }

    pub async fn load_treemap<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
    ) {
        if !matches!(self.treemap, LoadState::Ready(_)) {
            self.treemap = LoadState::Loading;
        }
        let mut url = format!("/bff/v1/veco/repo/{}/treemap", encode_repo_id(repo));
        if let Some(r) = git_ref {
            url.push_str("?ref=");
            url.push_str(&encode_segment(r));
        }
        match api.get_json::<TreemapResponse>(&url).await {
            Ok(tm) => self.treemap = LoadState::Ready(tm),
            Err(e) => self.treemap = LoadState::Error(e),
        }
    }

    pub async fn load_global_heatmap<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        owner: Option<&str>,
    ) {
        let mut url = "/bff/v1/veco/activity/heatmap?days=365".to_owned();
        if let Some(o) = owner.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&owner=");
            url.push_str(&encode_segment(o));
        }
        if let Ok(days) = api.get_json::<Vec<DailyCount>>(&url).await {
            self.global_heatmap = LoadState::Ready(days);
        }
    }

    pub async fn fetch_compare<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        base: &str,
        head: &str,
    ) -> Result<CompareResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/compare?base={}&head={}",
            encode_repo_id(repo),
            encode_segment(base),
            encode_segment(head)
        );
        api.get_json::<CompareResult>(&url).await
    }

    pub async fn load_compare<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        base: &str,
        head: &str,
    ) -> Result<CompareResult, UiError> {
        self.compare_base = base.to_owned();
        self.compare_head = head.to_owned();
        if !matches!(self.compare, LoadState::Ready(_)) {
            self.compare = LoadState::Loading;
        }
        match Self::fetch_compare(api, repo, base, head).await {
            Ok(res) => {
                self.compare = LoadState::Ready(res.clone());
                Ok(res)
            }
            Err(e) => {
                self.compare = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn fetch_commits_for_ref<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        repo: &str,
        git_ref: &str,
    ) -> Result<Vec<GitCommitItem>, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/commits?ref={}",
            encode_repo_id(repo),
            encode_segment(git_ref)
        );
        api.get_json(&url).await
    }

    pub async fn fetch_tree<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        path: &str,
    ) -> Result<RepoTreeView, UiError> {
        let mut url = format!(
            "/bff/v1/veco/repo/{}/tree?path={}",
            encode_repo_id(repo),
            encode_segment(path)
        );
        if let Some(r) = git_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        api.get_json(&url).await
    }

    pub async fn fetch_blob<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        path: &str,
    ) -> Result<RepoBlobView, UiError> {
        let mut url = format!(
            "/bff/v1/veco/repo/{}/blob?path={}",
            encode_repo_id(repo),
            encode_segment(path)
        );
        if let Some(r) = git_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        api.get_json(&url).await
    }

    pub async fn fetch_commit_detail<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        repo: &str,
        sha: &str,
    ) -> Result<GitCommitItem, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/commit/{}",
            encode_repo_id(repo),
            encode_segment(sha)
        );
        api.get_json(&url).await
    }

    pub async fn fetch_blame<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
        path: &str,
    ) -> Result<Vec<BlameLine>, UiError> {
        let mut url = format!(
            "/bff/v1/veco/repo/{}/blame?path={}",
            encode_repo_id(repo),
            encode_segment(path)
        );
        if let Some(r) = git_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        api.get_json(&url).await
    }

    // ---- Repos, Folders, Orgs ----

    pub async fn create_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateRepoReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_namespace_path(&req.owner) || !validate_segment(&req.name) {
            return Err(UiError::bad_request("invalid repository owner or name"));
        }
        let res: ActionResult = api.post_json("/bff/v1/veco/repos", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn create_folder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateFolderReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/folders", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn rename_folder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: RenameFolderReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/folders/rename", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn delete_folder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        path: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/folders?path={}", encode_segment(path));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn create_org<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateOrgReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/orgs", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn add_org_member<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
        req: OrgMemberReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/orgs/{}/members", encode_segment(org));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn remove_org_member<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
        user: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/orgs/{}/members/{}",
            encode_segment(org),
            encode_segment(user)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    // ---- Repo Interactions ----

    pub async fn toggle_star<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        starred: bool,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/star", encode_repo_id(repo));
        let res: ActionResult = api
            .post_json(&url, &ToggleBoolReq { value: starred })
            .await?;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn toggle_watch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        watching: bool,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/watch", encode_repo_id(repo));
        let res: ActionResult = api
            .post_json(&url, &ToggleBoolReq { value: watching })
            .await?;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn load_more_commits<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<usize, UiError> {
        let skip = self.commits.data().map(|c| c.len()).unwrap_or(0);
        let mut url = format!(
            "/bff/v1/veco/repo/{}/commits?limit=50&skip={skip}",
            encode_repo_id(repo)
        );
        if let Some(r) = self.active_ref.as_deref() {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        if let Some(fp) = self.commits_path_filter.as_deref()
            && !fp.is_empty()
        {
            url.push_str("&path=");
            url.push_str(&encode_segment(fp));
        }
        let next: Vec<GitCommitItem> = api.get_json(&url).await?;
        let added = next.len();
        self.commits_has_more = added >= 50;
        let mut merged = self.commits.data().cloned().unwrap_or_default();
        for c in next {
            if !merged.iter().any(|x| x.sha == c.sha) {
                merged.push(c);
            }
        }
        self.commits = LoadState::Ready(merged);
        Ok(added)
    }

    pub async fn fetch_patch_interdiff<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        patch_id: &str,
        from_rev: Option<&str>,
        to_rev: Option<&str>,
    ) -> Result<InterdiffResult, UiError> {
        let mut url = format!(
            "/bff/v1/veco/repo/{}/patches/{}/interdiff",
            encode_repo_id(repo),
            encode_segment(patch_id)
        );
        let mut sep = '?';
        if let Some(f) = from_rev.map(str::trim).filter(|s| !s.is_empty()) {
            url.push(sep);
            url.push_str("from_rev=");
            url.push_str(&encode_segment(f));
            sep = '&';
        }
        if let Some(t) = to_rev.map(str::trim).filter(|s| !s.is_empty()) {
            url.push(sep);
            url.push_str("to_rev=");
            url.push_str(&encode_segment(t));
        }
        api.get_json::<InterdiffResult>(&url).await
    }

    pub async fn fetch_jj_evolog<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        change_id: Option<&str>,
        rev: Option<&str>,
        limit: Option<usize>,
    ) -> Result<EvologReport, UiError> {
        let lim = limit.unwrap_or(50);
        let mut url = format!(
            "/bff/v1/veco/repo/{}/jj/evolog?limit={lim}",
            encode_repo_id(repo)
        );
        if let Some(cid) = change_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&change_id=");
            url.push_str(&encode_segment(cid));
        } else if let Some(r) = rev.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&rev=");
            url.push_str(&encode_segment(r));
        }
        api.get_json::<EvologReport>(&url).await
    }

    pub async fn fetch_jj_conflicts<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        rev: &str,
    ) -> Result<Vec<JjFileConflict>, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/jj/conflicts?rev={}",
            encode_repo_id(repo),
            encode_segment(rev)
        );
        api.get_json::<Vec<JjFileConflict>>(&url).await
    }

    pub async fn fetch_jj_ops<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        limit: Option<usize>,
    ) -> Result<Vec<JjOpEntry>, UiError> {
        let lim = limit.unwrap_or(50);
        let url = format!(
            "/bff/v1/veco/repo/{}/jj/ops?limit={lim}",
            encode_repo_id(repo)
        );
        api.get_json::<Vec<JjOpEntry>>(&url).await
    }

    pub async fn undo_jj_op<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        req: &JjUndoReq,
    ) -> Result<JjUndoReport, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/jj/undo", encode_repo_id(repo));
        api.post_json(&url, req).await
    }

    pub async fn sync_patch_stack<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        req: &StackSyncReq,
    ) -> Result<serde_json::Value, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/stack/sync",
            encode_repo_id(repo)
        );
        api.post_json(&url, req).await
    }

    pub async fn restack_patch_stack<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        req: &StackRestackReq,
    ) -> Result<StackRestackReport, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/stack/restack",
            encode_repo_id(repo)
        );
        api.post_json(&url, req).await
    }

    pub async fn merge_patch_stack<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        req: &StackMergeReq,
    ) -> Result<StackMergeReport, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/stack/merge",
            encode_repo_id(repo)
        );
        api.post_json(&url, req).await
    }

    pub async fn trigger_ci<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        repo: &str,
        req: TriggerCiReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/ci/trigger", encode_repo_id(repo));
        api.post_json(&url, &req).await
    }

    pub async fn fetch_ci_runs<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        branch: Option<&str>,
    ) -> Result<Vec<CastRunSummary>, UiError> {
        let mut url = format!(
            "/bff/v1/veco/repo/{}/ci/runs?limit=20",
            encode_repo_id(repo)
        );
        if let Some(b) = branch.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&branch=");
            url.push_str(&encode_segment(b));
        }
        api.get_json::<Vec<CastRunSummary>>(&url).await
    }

    pub async fn load_ci_runs<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        branch: Option<&str>,
    ) -> Result<Vec<CastRunSummary>, UiError> {
        match Self::fetch_ci_runs(api, repo, branch).await {
            Ok(runs) => {
                self.ci_runs = LoadState::Ready(runs.clone());
                Ok(runs)
            }
            Err(e) => {
                self.ci_runs = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn cancel_ci_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        run_id: &str,
        branch: Option<&str>,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/ci/runs/cancel", encode_repo_id(repo));
        let res: ActionResult = api
            .post_json(
                &url,
                &CancelCiRunReq {
                    id: run_id.to_owned(),
                },
            )
            .await?;
        let _ = self.load_ci_runs(api, repo, branch).await;
        Ok(res)
    }

    pub async fn create_tag<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CreateTagReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/tags", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.reload_active_summary(api).await;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_tag<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        tag: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/tags/{}",
            encode_repo_id(repo),
            encode_segment(tag)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.reload_active_summary(api).await;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn fork_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        self.fork_repo_with(api, repo, ForkRepoReq::default()).await
    }

    pub async fn fork_repo_with<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: ForkRepoReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/fork", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn sync_fork<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/sync-fork", encode_repo_id(repo));
        let res: ActionResult = api.post_empty(&url).await?;
        self.reload_active_summary(api).await;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn update_repo_settings<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: UpdateRepoReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/settings", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.reload_active_summary(api).await;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn move_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        dst: String,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/move", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &MoveRepoReq { dst }).await?;
        self.active_repo = None;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn trash_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/trash", encode_repo_id(repo));
        let res: ActionResult = api.post_empty(&url).await?;
        self.active_repo = None;
        self.load_overview(api).await;
        Ok(res)
    }

    // ---- Branches & Files ----

    pub async fn create_branch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CreateBranchReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/branches", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn delete_branch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        branch: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/branches/{}",
            encode_repo_id(repo),
            encode_segment(branch)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn save_file<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SaveFileReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/file", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.blob = None;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_file<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: DeleteFileReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/file", encode_repo_id(repo));
        let body = serde_json::to_value(&req)
            .map_err(|e| UiError::bad_request(format!("encode error: {e}")))?;
        let val = api.request_json("DELETE", &url, Some(body)).await?;
        let res: ActionResult = serde_json::from_value(val)
            .map_err(|e| UiError::upstream(format!("decode error: {e}")))?;
        self.blob = None;
        self.load_active_tab(api).await;
        Ok(res)
    }

    // ---- Issues ----

    pub async fn create_issue<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: String,
        req: CreateIssueReq,
    ) -> Result<ActionResult, UiError> {
        if req.title.trim().is_empty() {
            return Err(UiError::bad_request("issue title is required"));
        }
        let url = format!("/bff/v1/veco/repo/{}/issues", encode_repo_id(&repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.active_tab = RepoTab::Issues;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn comment_issue<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CommentIssueReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/comment", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn set_issue_state<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SetStateReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/state", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn update_issue_meta<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: UpdateIssueMetaReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/meta", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn edit_issue<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: EditIssueReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/edit", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn set_issue_milestone<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SetMilestoneReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/issues/milestone",
            encode_repo_id(repo)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn set_issue_pin<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SetPinReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/pin", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn set_issue_lock<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SetLockReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/lock", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn edit_issue_comment<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: EditCommentReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/issues/comment/edit",
            encode_repo_id(repo)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_issue<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/delete", encode_repo_id(repo));
        let res: ActionResult = api
            .post_json(&url, &ItemIdReq { id: id.to_owned() })
            .await?;
        self.active_issue_num = None;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn transfer_issue<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: TransferIssueReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/issues/transfer", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn post_react_issue<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        id: &str,
        req: &ReactReq,
    ) -> Result<GitIssue, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/issues/{}/react",
            encode_repo_id(repo),
            encode_segment(id)
        );
        api.post_json(&url, req).await
    }

    pub fn apply_issue_update(&mut self, updated: GitIssue) {
        if let LoadState::Ready(items) = &mut self.issues
            && let Some(slot) = items.iter_mut().find(|i| {
                (!updated.id.is_empty() && i.id == updated.id) || i.number == updated.number
            })
        {
            *slot = updated;
        }
    }

    pub async fn react_issue<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        id: &str,
        req: ReactReq,
    ) -> Result<GitIssue, UiError> {
        let updated = Self::post_react_issue(api, repo, id, &req).await?;
        self.apply_issue_update(updated.clone());
        Ok(updated)
    }

    pub async fn fetch_repo_forks<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
    ) -> Result<Vec<GitRepoSummary>, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/forks", encode_repo_id(repo));
        api.get_json(&url).await
    }

    pub async fn fetch_repo_branches<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
    ) -> Result<Vec<BranchInfo>, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/branches", encode_repo_id(repo));
        api.get_json(&url).await
    }

    pub async fn fetch_repo_templates<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        git_ref: Option<&str>,
    ) -> Result<RepoTemplates, UiError> {
        let mut url = format!("/bff/v1/veco/repo/{}/templates", encode_repo_id(repo));
        if let Some(r) = git_ref.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("?ref=");
            url.push_str(&encode_segment(r));
        }
        api.get_json(&url).await
    }

    pub async fn fetch_lfs_locks<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
    ) -> Result<Vec<LfsLockInfo>, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/lfs/locks", encode_repo_id(repo));
        api.get_json(&url).await
    }

    pub async fn fetch_patch_readiness<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<PatchReadiness, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/{}/readiness",
            encode_repo_id(repo),
            encode_segment(id)
        );
        api.get_json(&url).await
    }

    pub async fn fetch_patch_suggested_reviewers<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<Vec<ReviewerSuggestion>, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/{}/suggested-reviewers",
            encode_repo_id(repo),
            encode_segment(id)
        );
        api.get_json(&url).await
    }

    pub async fn post_react_patch<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        id: &str,
        req: &ReactReq,
    ) -> Result<GitPatch, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/{}/react",
            encode_repo_id(repo),
            encode_segment(id)
        );
        api.post_json(&url, req).await
    }

    pub fn apply_patch_update(&mut self, mut updated: GitPatch) {
        if let LoadState::Ready(items) = &mut self.patches
            && let Some(slot) = items.iter_mut().find(|p| {
                (!updated.id.is_empty() && p.id == updated.id) || p.number == updated.number
            })
        {
            if updated.checks.is_empty() {
                updated.checks = slot.checks.clone();
            }
            if updated.files.is_empty() {
                updated.files = slot.files.clone();
            }
            *slot = updated;
        }
    }

    pub async fn react_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        id: &str,
        req: ReactReq,
    ) -> Result<GitPatch, UiError> {
        let updated = Self::post_react_patch(api, repo, id, &req).await?;
        self.apply_patch_update(updated.clone());
        Ok(updated)
    }

    // ---- Patches ----

    pub async fn create_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: String,
        req: CreatePatchReq,
    ) -> Result<ActionResult, UiError> {
        if req.title.trim().is_empty() || req.head_branch.trim().is_empty() {
            return Err(UiError::bad_request(
                "patch title and head branch are required",
            ));
        }
        let url = format!("/bff/v1/veco/repo/{}/patches", encode_repo_id(&repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.active_tab = RepoTab::Patches;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn review_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: ReviewPatchReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/patches/review", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn merge_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: MergePatchReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/patches/merge", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn post_revert_patch<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        id: &str,
        req: &RevertPatchReq,
    ) -> Result<GitPatch, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/{}/revert",
            encode_repo_id(repo),
            encode_segment(id)
        );
        api.post_json(&url, req).await
    }

    pub async fn revert_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        id: &str,
        req: RevertPatchReq,
    ) -> Result<GitPatch, UiError> {
        let created = Self::post_revert_patch(api, repo, id, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(created)
    }

    pub async fn post_commit_cherry_pick<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        req: &CommitOpReq,
    ) -> Result<CommitOpResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/commit/cherry-pick",
            encode_repo_id(repo)
        );
        api.post_json(&url, req).await
    }

    pub async fn commit_cherry_pick<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CommitOpReq,
    ) -> Result<CommitOpResult, UiError> {
        let res = Self::post_commit_cherry_pick(api, repo, &req).await?;
        self.reload_active_summary(api).await;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn post_commit_revert<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        req: &CommitOpReq,
    ) -> Result<CommitOpResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/commit/revert", encode_repo_id(repo));
        api.post_json(&url, req).await
    }

    pub async fn commit_revert<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CommitOpReq,
    ) -> Result<CommitOpResult, UiError> {
        let res = Self::post_commit_revert(api, repo, &req).await?;
        self.reload_active_summary(api).await;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn upload_attachment<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        req: &UploadAttachmentReq,
    ) -> Result<AttachmentMeta, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/attachments", encode_repo_id(repo));
        api.post_json(&url, req).await
    }

    pub async fn set_patch_state<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SetStateReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/patches/state", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn fetch_patch_mergeable<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<PatchMergeability, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/mergeable?id={}",
            encode_repo_id(repo),
            encode_segment(id)
        );
        api.get_json(&url).await
    }

    pub async fn load_patch_mergeable<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<PatchMergeability, UiError> {
        let res = Self::fetch_patch_mergeable(api, repo, id).await?;
        self.patch_mergeability = Some(res.clone());
        Ok(res)
    }

    pub async fn fetch_patch_diff<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<CompareResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/diff?id={}",
            encode_repo_id(repo),
            encode_segment(id)
        );
        api.get_json(&url).await
    }

    pub async fn load_patch_diff<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<CompareResult, UiError> {
        self.patch_diff = LoadState::Loading;
        match Self::fetch_patch_diff(api, repo, id).await {
            Ok(res) => {
                self.patch_diff = LoadState::Ready(res.clone());
                Ok(res)
            }
            Err(e) => {
                self.patch_diff = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn update_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: UpdatePatchReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/patches/update", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn edit_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: EditPatchReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/patches/edit", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn label_patch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: LabelItemReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/patches/label", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn set_patch_milestone<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SetMilestoneReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/milestone",
            encode_repo_id(repo)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn set_patch_lock<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SetLockReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/patches/lock", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn edit_patch_comment<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: EditCommentReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/comment/edit",
            encode_repo_id(repo)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn update_patch_branch<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: UpdatePatchBranchReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/patches/update-branch",
            encode_repo_id(repo)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn create_release_link<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CreateReleaseLinkReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/releases/links", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_release_link<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        tag: &str,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/releases/links?tag={}&name={}",
            encode_repo_id(repo),
            encode_segment(tag),
            encode_segment(name)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    // ---- Releases & Wiki ----

    pub async fn create_release<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: String,
        req: CreateReleaseReq,
    ) -> Result<ActionResult, UiError> {
        if req.tag_name.trim().is_empty() || req.title.trim().is_empty() {
            return Err(UiError::bad_request(
                "tag name and release title are required",
            ));
        }
        let url = format!("/bff/v1/veco/repo/{}/releases", encode_repo_id(&repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.active_tab = RepoTab::Releases;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn edit_release<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: EditReleaseReq,
    ) -> Result<ActionResult, UiError> {
        if req.tag_name.trim().is_empty() || req.title.trim().is_empty() {
            return Err(UiError::bad_request(
                "tag name and release title are required",
            ));
        }
        let url = format!("/bff/v1/veco/repo/{}/releases/edit", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn fetch_releases<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
    ) -> Result<Vec<GitRelease>, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/releases", encode_repo_id(repo));
        api.get_json(&url).await
    }

    pub async fn upload_release_asset_raw<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        tag: &str,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/releases/{}/assets",
            encode_repo_id(repo),
            encode_segment(tag)
        );
        let val = api
            .upload_multipart(&url, Vec::new(), "file", filename, bytes)
            .await?;
        serde_json::from_value(val).map_err(|e| UiError::upstream(format!("decode error: {e}")))
    }

    pub async fn upload_release_asset<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        tag: &str,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<ActionResult, UiError> {
        let res = Self::upload_release_asset_raw(api, repo, tag, filename, bytes).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_release<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        tag: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/releases/{}",
            encode_repo_id(repo),
            encode_segment(tag)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn save_wiki<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: String,
        req: SaveWikiReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.slug) || req.title.trim().is_empty() {
            return Err(UiError::bad_request("invalid wiki slug or title"));
        }
        let url = format!("/bff/v1/veco/repo/{}/wiki", encode_repo_id(&repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.active_tab = RepoTab::Wiki;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_wiki<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        slug: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/wiki/{}",
            encode_repo_id(repo),
            encode_segment(slug)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn fetch_wiki_history<T: HaloTransport + ?Sized>(
        api: &T,
        repo: &str,
        slug: &str,
        limit: Option<u32>,
        commit: Option<&str>,
    ) -> Result<WikiHistoryResponse, UiError> {
        let lim = limit.unwrap_or(30);
        let mut url = format!(
            "/bff/v1/veco/repo/{}/wiki/history?slug={}&limit={lim}",
            encode_repo_id(repo),
            encode_segment(slug)
        );
        if let Some(c) = commit.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&commit=");
            url.push_str(&encode_segment(c));
        }
        api.get_json(&url).await
    }

    // ---- Mirrors, Radicle, Webhooks, Deploy Keys ----

    pub async fn save_mirror<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: SaveMirrorReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/mirrors", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn delete_mirror<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        mirror_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/mirrors/{}",
            encode_repo_id(repo),
            encode_segment(mirror_id)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn probe_mirror<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: ProbeMirrorReq,
    ) -> Result<MirrorProbeResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/mirrors/probe", encode_repo_id(repo));
        let res: MirrorProbeResult = api.post_json(&url, &req).await?;
        self.last_probe = Some(res.clone());
        Ok(res)
    }

    pub async fn sync_mirror<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/mirrors/sync", encode_repo_id(repo));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn set_radicle_publish<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        publish: bool,
    ) -> Result<ActionResult, UiError> {
        self.set_radicle_config(api, repo, publish, None).await
    }

    pub async fn set_radicle_config<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        publish: bool,
        scope: Option<String>,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/radicle", encode_repo_id(repo));
        let res: ActionResult = api
            .post_json(
                &url,
                &SetRadicleReq {
                    value: publish,
                    scope,
                },
            )
            .await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn add_webhook<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: AddWebhookReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/webhooks", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_webhook<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        hook_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/webhooks/{}",
            encode_repo_id(repo),
            encode_segment(hook_id)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn radicle_sync<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/radicle/sync", encode_repo_id(repo));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn radicle_delegate<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: RadicleDelegateReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/radicle/delegates",
            encode_repo_id(repo)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn load_radicle_node<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<RadicleNodeDetails, UiError> {
        if !matches!(self.radicle_node, LoadState::Ready(_)) {
            self.radicle_node = LoadState::Loading;
        }
        match api
            .get_json::<RadicleNodeDetails>("/bff/v1/veco/radicle/node")
            .await
        {
            Ok(details) => {
                self.radicle_node = LoadState::Ready(details.clone());
                Ok(details)
            }
            Err(e) => {
                self.radicle_node = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn load_radicle_external_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        rid: &str,
        rev: Option<&str>,
    ) -> Result<RadicleExternalRepoDetail, UiError> {
        self.radicle_external_repo = LoadState::Loading;
        let url = match rev.map(str::trim).filter(|s| !s.is_empty()) {
            Some(r) => format!(
                "/bff/v1/veco/radicle/repos/{}?rev={}",
                encode_segment(rid),
                encode_segment(r)
            ),
            None => format!("/bff/v1/veco/radicle/repos/{}", encode_segment(rid)),
        };
        match api.get_json::<RadicleExternalRepoDetail>(&url).await {
            Ok(detail) => {
                self.radicle_external_repo = LoadState::Ready(detail.clone());
                Ok(detail)
            }
            Err(e) => {
                self.radicle_external_repo = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn load_radicle_external_tree<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        rid: &str,
        rev: Option<&str>,
        path: &str,
    ) -> Result<Vec<RadicleExternalTreeEntry>, UiError> {
        let mut params = Vec::new();
        if let Some(r) = rev.filter(|s| !s.is_empty()) {
            params.push(format!("rev={}", encode_segment(r)));
        }
        if !path.is_empty() {
            params.push(format!("path={}", encode_segment(path)));
        }
        let qs = if params.is_empty() {
            String::new()
        } else {
            format!("?{}", params.join("&"))
        };
        let url = format!(
            "/bff/v1/veco/radicle/repos/{}/tree{qs}",
            encode_segment(rid)
        );
        api.get_json(&url).await
    }

    pub async fn load_radicle_external_blob<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        rid: &str,
        rev: Option<&str>,
        path: &str,
    ) -> Result<RadicleExternalBlobView, UiError> {
        let mut params = vec![format!("path={}", encode_segment(path))];
        if let Some(r) = rev.filter(|s| !s.is_empty()) {
            params.push(format!("rev={}", encode_segment(r)));
        }
        let url = format!(
            "/bff/v1/veco/radicle/repos/{}/blob?{}",
            encode_segment(rid),
            params.join("&")
        );
        api.get_json(&url).await
    }

    pub async fn radicle_import_external<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        rid: &str,
        req: RadicleImportExternalReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/radicle/repos/{}/import", encode_segment(rid));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_set_threshold<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        threshold: usize,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/radicle/threshold",
            encode_repo_id(repo)
        );
        let res: ActionResult = api
            .post_json(&url, &RadicleThresholdReq { threshold })
            .await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn radicle_act_proposal<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        revision_id: String,
        action: String,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/radicle/proposals",
            encode_repo_id(repo)
        );
        let res: ActionResult = api
            .post_json(
                &url,
                &RadicleProposalActionReq {
                    revision_id,
                    action,
                },
            )
            .await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn radicle_seed_external<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: RadicleSeedExternalReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/radicle/seed", &req).await?;
        let _ = self.load_radicle_node(api).await;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn radicle_unseed_external<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        rid: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/radicle/seed/{}", encode_segment(rid));
        let res: ActionResult = api.delete_json(&url).await?;
        let _ = self.load_radicle_node(api).await;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn radicle_fetch_rid<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: RadicleFetchExternalReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/radicle/fetch", &req).await?;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_connect_peer<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: RadicleConnectPeerReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/radicle/connect", &req).await?;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_disconnect_peer<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        nid: &str,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api
            .post_json(
                "/bff/v1/veco/radicle/disconnect",
                &RadiclePeerNidReq {
                    nid: nid.to_owned(),
                },
            )
            .await?;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_follow_peer<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: RadicleFollowPeerReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/radicle/follow", &req).await?;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_unfollow_peer<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        nid: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/radicle/follow/{}", encode_segment(nid));
        let res: ActionResult = api.delete_json(&url).await?;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_block_peer<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        nid: &str,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api
            .post_json(
                "/bff/v1/veco/radicle/block",
                &RadiclePeerNidReq {
                    nid: nid.to_owned(),
                },
            )
            .await?;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_announce_inventory<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_empty("/bff/v1/veco/radicle/inventory").await?;
        let _ = self.load_radicle_node(api).await;
        Ok(res)
    }

    pub async fn radicle_reconcile<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        reinit_missing: bool,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api
            .post_json(
                "/bff/v1/veco/radicle/reconcile",
                &RadicleReconcileReq { reinit_missing },
            )
            .await?;
        let _ = self.load_radicle_node(api).await;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn load_webhook_deliveries<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<Vec<WebhookDelivery>, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/webhooks/deliveries?limit=50",
            encode_repo_id(repo)
        );
        let list: Vec<WebhookDelivery> = api.get_json(&url).await?;
        self.webhook_deliveries = LoadState::Ready(list.clone());
        Ok(list)
    }

    pub async fn test_webhook<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        hook_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/webhooks/{}/test",
            encode_repo_id(repo),
            encode_segment(hook_id)
        );
        let res: ActionResult = api.post_empty(&url).await?;
        let _ = self.load_webhook_deliveries(api, repo).await;
        Ok(res)
    }

    pub async fn replay_webhook<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        delivery_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/webhooks/replay", encode_repo_id(repo));
        let res: ActionResult = api
            .post_json(
                &url,
                &ReplayWebhookReq {
                    delivery_id: delivery_id.to_owned(),
                },
            )
            .await?;
        let _ = self.load_webhook_deliveries(api, repo).await;
        Ok(res)
    }

    pub async fn add_deploy_key<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: AddDeployKeyReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/deploy-keys", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_deploy_key<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        key_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/deploy-keys/{}",
            encode_repo_id(repo),
            encode_segment(key_id)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    // ---- Global Search, Trash, Admin, PATs ----

    pub async fn search<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        query: &str,
    ) -> Result<Vec<SearchHit>, UiError> {
        self.search_with(
            api,
            &SearchOptions {
                query: query.to_owned(),
                ..Default::default()
            },
        )
        .await
    }

    pub async fn search_with<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        opts: &SearchOptions,
    ) -> Result<Vec<SearchHit>, UiError> {
        self.search_hits = LoadState::Loading;
        let mut url = format!("/bff/v1/veco/search?q={}", encode_segment(&opts.query));
        if let Some(repo) = opts
            .repo
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            url.push_str("&repo=");
            url.push_str(&encode_segment(repo));
        }
        if opts.commits {
            url.push_str("&commits=true");
        }
        if opts.regex {
            url.push_str("&regex=true");
        }
        if let Some(lim) = opts.limit {
            url.push_str(&format!("&limit={lim}"));
        }
        match api.get_json::<Vec<SearchHit>>(&url).await {
            Ok(hits) => {
                self.search_hits = LoadState::Ready(hits.clone());
                Ok(hits)
            }
            Err(e) => {
                self.search_hits = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn search_issues<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        opts: &TrackerSearchOptions,
    ) -> Result<Vec<GlobalIssueItem>, UiError> {
        self.search_issue_hits = LoadState::Loading;
        let url = tracker_search_url("/bff/v1/veco/search/issues", opts);
        match api.get_json::<Vec<GlobalIssueItem>>(&url).await {
            Ok(hits) => {
                self.search_issue_hits = LoadState::Ready(hits.clone());
                Ok(hits)
            }
            Err(e) => {
                self.search_issue_hits = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn search_patches<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        opts: &TrackerSearchOptions,
    ) -> Result<Vec<GlobalPatchItem>, UiError> {
        self.search_patch_hits = LoadState::Loading;
        let url = tracker_search_url("/bff/v1/veco/search/patches", opts);
        match api.get_json::<Vec<GlobalPatchItem>>(&url).await {
            Ok(hits) => {
                self.search_patch_hits = LoadState::Ready(hits.clone());
                Ok(hits)
            }
            Err(e) => {
                self.search_patch_hits = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn restore_trash<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        self.restore_trash_to(api, id, None).await
    }

    pub async fn restore_trash_to<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
        to: Option<String>,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/trash/{}/restore", encode_segment(id));
        let res: ActionResult = api.post_json(&url, &RestoreTrashReq { to }).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn purge_trash<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/trash/{}/purge", encode_segment(id));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn load_acl_audit<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<Vec<AclAuditEntry>, UiError> {
        let filter = self.acl_audit_filter.clone();
        self.load_acl_audit_filtered(api, filter).await
    }

    pub async fn load_acl_audit_filtered<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        filter: AclAuditFilter,
    ) -> Result<Vec<AclAuditEntry>, UiError> {
        let lim = filter.limit.unwrap_or(50);
        let mut url = format!("/bff/v1/veco/acl/audit?limit={lim}");
        if let Some(p) = filter
            .principal
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            url.push_str("&principal=");
            url.push_str(&encode_segment(p));
        }
        if let Some(p) = filter
            .path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            url.push_str("&path=");
            url.push_str(&encode_segment(p));
        }
        if let Some(a) = filter
            .action
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            url.push_str("&action=");
            url.push_str(&encode_segment(a));
        }
        if filter.denied_only {
            url.push_str("&denied_only=true");
        }
        self.acl_audit_filter = filter;
        let entries: Vec<AclAuditEntry> = api.get_json(&url).await?;
        self.acl_audit = LoadState::Ready(entries.clone());
        Ok(entries)
    }

    pub async fn load_acl_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<AclPolicyResponse, UiError> {
        self.acl_policy = LoadState::Loading;
        match api
            .get_json::<AclPolicyResponse>("/bff/v1/veco/acl/policy")
            .await
        {
            Ok(pol) => {
                self.acl_policy = LoadState::Ready(pol.clone());
                Ok(pol)
            }
            Err(e) => {
                self.acl_policy = LoadState::Error(e.clone());
                Err(e)
            }
        }
    }

    pub async fn save_acl_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        toml: String,
    ) -> Result<ActionResult, UiError> {
        let body = serde_json::to_value(UpdateAclPolicyReq { toml })
            .map_err(|e| UiError::bad_request(format!("encode error: {e}")))?;
        let val = api
            .request_json("PUT", "/bff/v1/veco/acl/policy", Some(body))
            .await?;
        let res: ActionResult = serde_json::from_value(val)
            .map_err(|e| UiError::upstream(format!("decode error: {e}")))?;
        let _ = self.load_acl_policy(api).await;
        Ok(res)
    }

    pub async fn check_acl<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AclCheckReq,
    ) -> Result<AclCheckDecision, UiError> {
        let dec: AclCheckDecision = api.post_json("/bff/v1/veco/acl/check", &req).await?;
        self.acl_decision = Some(dec.clone());
        Ok(dec)
    }

    pub async fn create_team<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
        req: CreateTeamReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/orgs/{}/teams", encode_segment(org));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn delete_team<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
        team: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/orgs/{}/teams/{}",
            encode_segment(org),
            encode_segment(team)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn add_team_member<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
        team: &str,
        req: TeamMemberReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/orgs/{}/teams/{}/members",
            encode_segment(org),
            encode_segment(team)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn remove_team_member<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
        team: &str,
        user: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/orgs/{}/teams/{}/members/{}",
            encode_segment(org),
            encode_segment(team),
            encode_segment(user)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn create_user<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateUserReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/users", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn delete_user<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        username: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/users/{}", encode_segment(username));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn load_doctor<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<DoctorReport, UiError> {
        let report: DoctorReport = api.get_json("/bff/v1/veco/doctor").await?;
        self.doctor = LoadState::Ready(report.clone());
        Ok(report)
    }

    pub async fn create_pat<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        mut req: CreatePatReq,
    ) -> Result<CreatedPat, UiError> {
        if req.name.trim().is_empty() {
            return Err(UiError::bad_request("token name is required"));
        }
        if req.scopes.is_empty() {
            req.scopes = vec!["write".to_owned()];
        }
        let pat: CreatedPat = api.post_json("/bff/v1/veco/tokens", &req).await?;
        self.last_pat = Some(pat.clone());
        self.load_overview(api).await;
        Ok(pat)
    }

    pub async fn revoke_pat<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/tokens/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    // ---- Collaborators, Branch Protections, Labels, Milestones, Org/User/Hostkey ----

    pub async fn add_collaborator<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CollaboratorReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/collaborators", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn remove_collaborator<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        username: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/collaborators/{}",
            encode_repo_id(repo),
            encode_segment(username)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn add_branch_protection<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: BranchProtectionReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/branch-protections",
            encode_repo_id(repo)
        );
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn delete_branch_protection<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/branch-protections/{}",
            encode_repo_id(repo),
            encode_segment(id)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn create_label<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CreateLabelReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/labels", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn delete_label<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/labels/{}",
            encode_repo_id(repo),
            encode_segment(name)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn create_milestone<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: CreateMilestoneReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/milestones", encode_repo_id(repo));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn delete_milestone<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        title: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/milestones/{}",
            encode_repo_id(repo),
            encode_segment(title)
        );
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
        Ok(res)
    }

    pub async fn update_org<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
        req: UpdateOrgReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/orgs/{}/settings", encode_segment(org));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn delete_org<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/orgs/{}", encode_segment(org));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn update_user_profile<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: UpdateUserProfileReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/user/profile", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn add_gpg_key<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddGpgKeyReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/user/gpg-keys", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn delete_gpg_key<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        key_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/user/gpg-keys/{}", encode_segment(key_id));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn set_mirror_namespace<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: MirrorNamespaceReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api
            .post_json("/bff/v1/veco/mirrors/namespace", &req)
            .await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn trust_mirror_hostkey<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: TrustHostkeyReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/veco/mirrors/hostkey", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }
}

fn tracker_search_url(base: &str, opts: &TrackerSearchOptions) -> String {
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
        params.push(format!("limit={lim}"));
    }
    if params.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{}", params.join("&"))
    }
}

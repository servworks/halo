//! Pure Rust state store for the `veco` forge plugin with full repo, collab, and settings actions.

use crate::protocol::{
    AclAuditEntry, AddDeployKeyReq, AddWebhookReq, BlameLine, CommentIssueReq, CreateBranchReq,
    CreateFolderReq, CreateIssueReq, CreateOrgReq, CreatePatReq, CreatePatchReq, CreateReleaseReq,
    CreateRepoReq, CreatedPat, DeleteFileReq, DoctorReport, GitCommitItem, GitIssue, GitPatch,
    GitRelease, GitRepoSummary, MergePatchReq, MirrorLink, MirrorProbeResult, MoveRepoReq,
    OrgMemberReq, ProbeMirrorReq, RadicleRepoState, RenameFolderReq, RepoBlobView,
    RepoSettingsView, RepoTab, RepoTreeView, ReviewPatchReq, SaveFileReq, SaveMirrorReq,
    SaveWikiReq, SearchHit, SetStateReq, ToggleBoolReq, UpdateIssueMetaReq, UpdateRepoReq,
    VecoOverview, WikiPage,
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
    pub blob: Option<RepoBlobView>,
    pub commits: LoadState<Vec<GitCommitItem>>,
    pub active_commit: Option<GitCommitItem>,
    pub blame: Option<Vec<BlameLine>>,
    pub issues: LoadState<Vec<GitIssue>>,
    pub active_issue_num: Option<u64>,
    pub patches: LoadState<Vec<GitPatch>>,
    pub active_patch_num: Option<u64>,
    pub releases: LoadState<Vec<GitRelease>>,
    pub wiki: LoadState<Vec<WikiPage>>,
    pub mirrors: LoadState<Vec<MirrorLink>>,
    pub last_probe: Option<MirrorProbeResult>,
    pub radicle: LoadState<RadicleRepoState>,
    pub settings: LoadState<RepoSettingsView>,
    pub search_hits: LoadState<Vec<SearchHit>>,
    pub acl_audit: LoadState<Vec<AclAuditEntry>>,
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
        self.overview = LoadState::Loading;
        match api.get_json::<VecoOverview>("/bff/v1/veco/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    /// Opens a repository by loading its summary and the requested tab.
    pub async fn open_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        full_name: String,
        tab: RepoTab,
    ) {
        if !validate_namespace_path(&full_name) {
            self.tree = LoadState::Error(UiError::bad_request("invalid repository path"));
            return;
        }
        self.active_tab = tab;
        self.blob = None;
        self.blame = None;
        self.active_commit = None;
        self.active_issue_num = None;
        self.active_patch_num = None;
        self.root_entries.clear();
        let url = format!("/bff/v1/veco/repo/{}/summary", encode_repo_id(&full_name));
        match api.get_json::<GitRepoSummary>(&url).await {
            Ok(summary) => {
                self.active_ref = Some(summary.default_branch.clone());
                self.active_repo = Some(summary);
                self.load_active_tab(api).await;
            }
            Err(err) => self.tree = LoadState::Error(err),
        }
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
                self.tree = LoadState::Loading;
                match self.fetch_tree(api, &repo, git_ref.as_deref(), "").await {
                    Ok(t) => {
                        self.root_entries = t.entries.clone();
                        self.tree = LoadState::Ready(t);
                    }
                    Err(e) => self.tree = LoadState::Error(e),
                }
                // Preload commits and releases in background if not loaded for home sidebar & stats bar
                let mut c_url = format!("/bff/v1/veco/repo/{encoded}/commits");
                if let Some(r) = &git_ref {
                    c_url.push_str("?ref=");
                    c_url.push_str(&encode_segment(r));
                }
                if let Ok(c) = api.get_json::<Vec<GitCommitItem>>(&c_url).await {
                    self.commits = LoadState::Ready(c);
                }
                let r_url = format!("/bff/v1/veco/repo/{encoded}/releases");
                if let Ok(rels) = api.get_json::<Vec<GitRelease>>(&r_url).await {
                    self.releases = LoadState::Ready(rels);
                }
            }
            RepoTab::Commits | RepoTab::Branches | RepoTab::Compare | RepoTab::Activity => {
                self.commits = LoadState::Loading;
                let mut url = format!("/bff/v1/veco/repo/{encoded}/commits");
                if let Some(r) = git_ref {
                    url.push_str("?ref=");
                    url.push_str(&encode_segment(&r));
                }
                match api.get_json::<Vec<GitCommitItem>>(&url).await {
                    Ok(c) => self.commits = LoadState::Ready(c),
                    Err(e) => self.commits = LoadState::Error(e),
                }
                if self.active_tab == RepoTab::Activity {
                    let i_url = format!("/bff/v1/veco/repo/{encoded}/issues");
                    if let Ok(i) = api.get_json::<Vec<GitIssue>>(&i_url).await {
                        self.issues = LoadState::Ready(i);
                    }
                    let p_url = format!("/bff/v1/veco/repo/{encoded}/patches");
                    if let Ok(p) = api.get_json::<Vec<GitPatch>>(&p_url).await {
                        self.patches = LoadState::Ready(p);
                    }
                    let r_url = format!("/bff/v1/veco/repo/{encoded}/releases");
                    if let Ok(r) = api.get_json::<Vec<GitRelease>>(&r_url).await {
                        self.releases = LoadState::Ready(r);
                    }
                }
            }
            RepoTab::Issues => {
                self.issues = LoadState::Loading;
                let url = format!("/bff/v1/veco/repo/{encoded}/issues");
                match api.get_json::<Vec<GitIssue>>(&url).await {
                    Ok(i) => self.issues = LoadState::Ready(i),
                    Err(e) => self.issues = LoadState::Error(e),
                }
            }
            RepoTab::Patches => {
                self.patches = LoadState::Loading;
                let url = format!("/bff/v1/veco/repo/{encoded}/patches");
                match api.get_json::<Vec<GitPatch>>(&url).await {
                    Ok(p) => self.patches = LoadState::Ready(p),
                    Err(e) => self.patches = LoadState::Error(e),
                }
            }
            RepoTab::Releases | RepoTab::Tags => {
                self.releases = LoadState::Loading;
                let url = format!("/bff/v1/veco/repo/{encoded}/releases");
                match api.get_json::<Vec<GitRelease>>(&url).await {
                    Ok(r) => self.releases = LoadState::Ready(r),
                    Err(e) => self.releases = LoadState::Error(e),
                }
            }
            RepoTab::Wiki => {
                self.wiki = LoadState::Loading;
                let url = format!("/bff/v1/veco/repo/{encoded}/wiki");
                match api.get_json::<Vec<WikiPage>>(&url).await {
                    Ok(w) => self.wiki = LoadState::Ready(w),
                    Err(e) => self.wiki = LoadState::Error(e),
                }
            }
            RepoTab::Mirrors => {
                self.mirrors = LoadState::Loading;
                let url = format!("/bff/v1/veco/repo/{encoded}/mirrors");
                match api.get_json::<Vec<MirrorLink>>(&url).await {
                    Ok(m) => self.mirrors = LoadState::Ready(m),
                    Err(e) => self.mirrors = LoadState::Error(e),
                }
            }
            RepoTab::Radicle => {
                self.radicle = LoadState::Loading;
                let url = format!("/bff/v1/veco/repo/{encoded}/radicle");
                match api.get_json::<RadicleRepoState>(&url).await {
                    Ok(r) => self.radicle = LoadState::Ready(r),
                    Err(e) => self.radicle = LoadState::Error(e),
                }
            }
            RepoTab::Settings => {
                self.settings = LoadState::Loading;
                let url = format!("/bff/v1/veco/repo/{encoded}/settings");
                match api.get_json::<RepoSettingsView>(&url).await {
                    Ok(s) => {
                        self.mirrors = LoadState::Ready(s.mirrors.clone());
                        self.radicle = LoadState::Ready(s.radicle.clone());
                        self.settings = LoadState::Ready(s);
                    }
                    Err(e) => self.settings = LoadState::Error(e),
                }
            }
        }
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

    pub async fn fork_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/repo/{}/fork", encode_repo_id(repo));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_overview(api).await;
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
        let url = format!("/bff/v1/veco/repo/{}/radicle", encode_repo_id(repo));
        let res: ActionResult = api
            .post_json(&url, &ToggleBoolReq { value: publish })
            .await?;
        self.load_active_tab(api).await;
        self.reload_active_summary(api).await;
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

    pub async fn replay_webhook<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        repo: &str,
        hook_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/veco/repo/{}/webhooks/{}/replay",
            encode_repo_id(repo),
            encode_segment(hook_id)
        );
        api.post_empty(&url).await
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
        let url = format!("/bff/v1/veco/search?q={}", encode_segment(query));
        let hits: Vec<SearchHit> = api.get_json(&url).await?;
        self.search_hits = LoadState::Ready(hits.clone());
        Ok(hits)
    }

    pub async fn restore_trash<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/veco/trash/{}/restore", encode_segment(id));
        let res: ActionResult = api.post_empty(&url).await?;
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
        let entries: Vec<AclAuditEntry> = api.get_json("/bff/v1/veco/acl/audit").await?;
        self.acl_audit = LoadState::Ready(entries.clone());
        Ok(entries)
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
}

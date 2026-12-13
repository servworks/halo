//! Pure Rust state store for the `veco` forge plugin with strict lazy per-tab hydration.

use crate::protocol::{
    AclAuditEntry, BlameLine, CreateIssueReq, CreatePatReq, CreatePatchReq, CreateReleaseReq,
    CreateRepoReq, CreatedPat, DoctorReport, GitCommitItem, GitIssue, GitPatch, GitRelease,
    GitRepoSummary, MirrorLink, RadicleRepoState, RepoBlobView, RepoSettingsView, RepoTab,
    RepoTreeView, SaveWikiReq, SearchHit, VecoOverview, WikiPage,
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
    pub blob: Option<RepoBlobView>,
    pub commits: LoadState<Vec<GitCommitItem>>,
    pub active_commit: Option<GitCommitItem>,
    pub blame: Option<Vec<BlameLine>>,
    pub issues: LoadState<Vec<GitIssue>>,
    pub patches: LoadState<Vec<GitPatch>>,
    pub releases: LoadState<Vec<GitRelease>>,
    pub wiki: LoadState<Vec<WikiPage>>,
    pub mirrors: LoadState<Vec<MirrorLink>>,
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

    /// Opens a repository by loading only its summary and the requested tab.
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

    pub async fn load_active_tab<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        let Some(repo) = self.active_repo.as_ref().map(|r| r.full_name.clone()) else {
            return;
        };
        let git_ref = self.active_ref.clone();
        let encoded = encode_repo_id(&repo);
        match self.active_tab {
            RepoTab::Code => {
                self.tree = LoadState::Loading;
                match self.fetch_tree(api, &repo, git_ref.as_deref(), "").await {
                    Ok(t) => self.tree = LoadState::Ready(t),
                    Err(e) => self.tree = LoadState::Error(e),
                }
            }
            RepoTab::Commits => {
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
            RepoTab::Releases => {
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
                    Ok(s) => self.settings = LoadState::Ready(s),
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
        Ok(res)
    }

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
        Ok(res)
    }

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
            req.scopes = vec!["repo:read".to_owned()];
        }
        let pat: CreatedPat = api.post_json("/bff/v1/veco/tokens", &req).await?;
        self.last_pat = Some(pat.clone());
        Ok(pat)
    }
}

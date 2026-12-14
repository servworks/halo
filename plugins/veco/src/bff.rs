//! Veco BFF plugin: Unix-socket/HTTP client matching upstream `veco` API, Markdown sanitization, and syntect highlighting.

use crate::highlight::{highlight_code, html_escape};
use crate::protocol::{
    AccessTokenSummary, AclAuditEntry, AddDeployKeyReq, AddGpgKeyReq, AddWebhookReq, BlameLine,
    BookFlatEntry, BookItem, BranchInfo, BranchProtection, BranchProtectionReq, CiCheck,
    CollaboratorReq, CommentIssueReq, CompareResult, CreateBranchReq, CreateFolderReq,
    CreateIssueReq, CreateLabelReq, CreateMilestoneReq, CreateOrgReq, CreatePatReq, CreatePatchReq,
    CreateReleaseReq, CreateRepoReq, CreatedPat, DeleteFileReq, DoctorReport, GitCommitItem,
    GitFolder, GitIssue, GitOrgSummary, GitPatch, GitRelease, GitRepoSummary, GitUserSummary,
    GlobalIssueItem, GlobalPatchItem, GpgKeyItem, IssueComment, KnownHostEntry, MergePatchReq,
    MirrorLink, MirrorNamespaceReq, MirrorProbeResult, MoveRepoReq, OrgMemberReq, OrgTeam,
    PatchFileDiff, PatchReview, ProbeMirrorReq, RadicleGlobalStatus, RadicleRepoState,
    ReleaseAsset, RenameFolderReq, RepoBlobView, RepoBook, RepoBookChapter, RepoCollaborator,
    RepoLabel, RepoMilestone, RepoSettingsView, RepoTreeView, RepoWebhook, ReviewPatchReq,
    SaveFileReq, SaveMirrorReq, SaveWikiReq, SearchHit, SetRadicleReq, SetStateReq, ToggleBoolReq,
    TrashEntry, TreeEntry, TrustHostkeyReq, UpdateIssueMetaReq, UpdateOrgReq, UpdateRepoReq,
    UpdateUserProfileReq, VecoOverview, WikiPage, compute_language_shares,
};
use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header as axum_header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use bytes::Bytes;
use halo_core::format::validate_namespace_path;
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    env_cred_or_path, env_path, env_str,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, ReadyzInfo, SshKeyItem,
    routes::{decode_percent, encode_path_segments, encode_repo_id, encode_segment},
};
use http_body_util::{BodyExt, Full};
use hyper::{Request, header};
use hyper_util::rt::TokioIo;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UnixStream;

/// Renders Markdown to sanitized HTML with theme-aware `.hl-*` code block highlighting.
pub fn render_markdown_safe(src: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    let parser = Parser::new_ext(src, opts);

    let mut events: Vec<Event<'_>> = Vec::new();
    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();

    for ev in parser {
        match ev {
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                code_buf.clear();
                code_lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
            }
            Event::End(TagEnd::CodeBlock) if in_code_block => {
                in_code_block = false;
                let highlighted = highlight_code(&code_buf, &code_lang);
                let block = format!(
                    r#"<div class="md-code-wrap"><pre><code>{highlighted}</code></pre></div>"#
                );
                events.push(Event::Html(block.into()));
            }
            Event::Text(t) if in_code_block => {
                code_buf.push_str(&t);
            }
            other => events.push(other),
        }
    }

    let mut raw_html = String::with_capacity(src.len() + 64);
    html::push_html(&mut raw_html, events.into_iter());
    let mut cleaner = ammonia::Builder::default();
    cleaner.add_allowed_classes(
        "span",
        &[
            "hl-kw", "hl-str", "hl-com", "hl-num", "hl-ty", "hl-fn", "hl-attr", "hl-op", "hl-punct",
        ],
    );
    cleaner.add_allowed_classes("div", &["md-code-wrap", "md-alert", "md-alert-title"]);
    cleaner.clean(&raw_html).to_string()
}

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
            cache_ttl_secs: 3,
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
        let state = Arc::new(VecoRouteState {
            host,
            backend: Arc::clone(&self.backend),
        });
        Ok(Router::new()
            .route("/bff/v1/veco/overview", get(veco_overview))
            .route("/bff/v1/veco/repos", post(veco_create_repo))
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
            .route("/bff/v1/veco/repo/{repo}/summary", get(veco_repo_summary))
            .route("/bff/v1/veco/repo/{repo}/star", post(veco_toggle_star))
            .route("/bff/v1/veco/repo/{repo}/watch", post(veco_toggle_watch))
            .route("/bff/v1/veco/repo/{repo}/fork", post(veco_fork_repo))
            .route("/bff/v1/veco/repo/{repo}/move", post(veco_move_repo))
            .route("/bff/v1/veco/repo/{repo}/trash", post(veco_trash_repo))
            .route("/bff/v1/veco/repo/{repo}/tree", get(veco_tree))
            .route("/bff/v1/veco/repo/{repo}/files", get(veco_files_list))
            .route("/bff/v1/veco/repo/{repo}/blob", get(veco_blob))
            .route("/bff/v1/veco/repo/{repo}/raw", get(veco_raw_file))
            .route("/bff/v1/veco/repo/{repo}/rss", get(veco_rss))
            .route("/bff/v1/veco/repo/{repo}/book", get(veco_book))
            .route(
                "/bff/v1/veco/repo/{repo}/book/chapter",
                get(veco_book_chapter),
            )
            .route("/bff/v1/veco/repo/{repo}/compare", get(veco_compare))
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
            .route("/bff/v1/veco/repo/{repo}/commits", get(veco_commits))
            .route(
                "/bff/v1/veco/repo/{repo}/commit/{sha}",
                get(veco_commit_detail),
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
                "/bff/v1/veco/repo/{repo}/patches",
                get(veco_patches).post(veco_create_patch),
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
                "/bff/v1/veco/repo/{repo}/settings",
                get(veco_settings).post(veco_update_settings),
            )
            .route("/bff/v1/veco/repo/{repo}/webhooks", post(veco_add_webhook))
            .route(
                "/bff/v1/veco/repo/{repo}/webhooks/{hook_id}",
                delete(veco_delete_webhook),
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
            .route("/bff/v1/veco/trash/{id}/restore", post(veco_restore_trash))
            .route("/bff/v1/veco/trash/{id}/purge", delete(veco_purge_trash))
            .route("/bff/v1/veco/acl/audit", get(veco_acl_audit))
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
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.fork_repo(&id, &repo).await?))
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
    let mut rh = HeaderMap::new();
    rh.insert(
        axum_header::CONTENT_TYPE,
        HeaderValue::from_str(&ct)
            .unwrap_or_else(|_| HeaderValue::from_static("text/plain; charset=utf-8")),
    );
    if q.download.unwrap_or(false) {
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
    let name = repo.rsplit('/').next().unwrap_or("repo");
    let ct = if fmt == "zip" {
        "application/zip"
    } else {
        "application/gzip"
    };
    let mut rh = HeaderMap::new();
    rh.insert(axum_header::CONTENT_TYPE, HeaderValue::from_static(ct));
    if let Ok(cd) =
        HeaderValue::from_str(&format!("attachment; filename=\"{name}-{git_ref}.{fmt}\""))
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

async fn veco_commits(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<Vec<GitCommitItem>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .backend
            .commits(&id, &repo, q.git_ref.as_deref())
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

async fn veco_delete_release(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, tag)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let tag = decode_percent(&tag);
    Ok(Json(state.backend.delete_release(&id, &repo, &tag).await?))
}

async fn veco_upload_release_asset(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, tag)): Path<(String, String)>,
    mut multipart: Multipart,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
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
    let repo = decode_percent(&repo);
    let tag = decode_percent(&tag);
    let name = decode_percent(&name);
    let bytes = state
        .backend
        .download_release_asset(&id, &repo, &tag, &name)
        .await?;
    let mut rh = HeaderMap::new();
    rh.insert(
        axum_header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    let safe_name = name.replace('"', "_");
    if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\"")) {
        rh.insert(axum_header::CONTENT_DISPOSITION, cd);
    }
    Ok((StatusCode::OK, rh, bytes).into_response())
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

async fn veco_replay_webhook(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, hook_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(
        state.backend.replay_webhook(&id, &repo, &hook_id).await?,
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
    let repo = decode_percent(&repo);
    let rule_id = decode_percent(&rule_id);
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
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.create_label(&id, &repo, &req).await?))
}

async fn veco_delete_label(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((repo, name)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
    let name = decode_percent(&name);
    Ok(Json(state.backend.delete_label(&id, &repo, &name).await?))
}

async fn veco_create_milestone(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateMilestoneReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let repo = decode_percent(&repo);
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
    let repo = decode_percent(&repo);
    let title = decode_percent(&title);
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
}

async fn veco_search(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> BffResult<Json<Vec<SearchHit>>> {
    let id = state.host.identity(&headers);
    Ok(Json(state.backend.search(&id, &q.q).await?))
}

async fn veco_restore_trash(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(trash_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.restore_trash(&id, &trash_id).await?))
}

async fn veco_purge_trash(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(trash_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "veco")?;
    Ok(Json(state.backend.purge_trash(&id, &trash_id).await?))
}

async fn veco_acl_audit(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<AclAuditEntry>>> {
    let id = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.acl_audit(&id).await?))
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
        }
    }

    fn service_admin_identity(&self, caller: &Identity) -> Identity {
        let mut roles = caller.roles.clone();
        roles.insert(self.admin_group.clone());
        Identity {
            user: Some(
                caller
                    .user
                    .clone()
                    .filter(|u| !u.trim().is_empty())
                    .unwrap_or_else(|| self.admin_user.clone()),
            ),
            roles,
        }
    }

    fn is_veco_admin(&self, caller: &Identity, users: &[GitUserSummary]) -> bool {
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
        if let Some(tok) = self.token.reload() {
            out.push(("authorization".to_owned(), format!("Bearer {tok}")));
        }
        if let Some(secret) = self.proxy_secret.reload() {
            out.push(("x-halo-proxy-secret".to_owned(), secret));
        }
        if let Some(user) = &caller.user {
            out.push(("x-forwarded-preferred-username".to_owned(), user.clone()));
            out.push(("x-forwarded-user".to_owned(), user.clone()));
        }
        if !caller.roles.is_empty() {
            let mut roles: Vec<&str> = caller.roles.iter().map(String::as_str).collect();
            roles.sort();
            out.push(("x-forwarded-groups".to_owned(), roles.join(",")));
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
        let hdrs = self.build_headers(caller, content_type).await;
        if let Some(base) = &self.http_url {
            let url = format!("{}{}", base.trim_end_matches('/'), path_and_query);
            let m = reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|e| BffError::internal(format!("bad method: {e}")))?;
            let mut req = self.http.request(m, &url);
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
        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            return Err(BffError::from_upstream_response(
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                &text,
            ));
        }
        Ok(bytes)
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
        let text = self.call(method, path, caller, bytes, ct).await?;
        if text.trim().is_empty() {
            return Ok(serde_json::json!({}));
        }
        serde_json::from_str(&text)
            .map_err(|e| BffError::upstream(format!("invalid veco JSON from {path}: {e}")))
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
        for root in roots {
            let mut queue: Vec<(String, usize)> = vec![(root.clone(), 0)];
            while let Some((ns, depth)) = queue.pop() {
                if depth > 4 {
                    continue;
                }
                let q = format!("/api/v1/veco/folders?path={}", encode_segment(&ns));
                let Ok(val) = self.call_json("GET", &q, caller, None).await else {
                    continue;
                };
                for entry in arr_from(Some(val), "entries") {
                    if s(&entry, "kind") != "folder" {
                        continue;
                    }
                    let full = s(&entry, "path").trim_matches('/').to_owned();
                    let derived = derive_folder_chain(&full);
                    let mut pushed_new = false;
                    for f in derived {
                        let key = f.full_path.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) = seen.entry(key) {
                            e.insert(f);
                            pushed_new = true;
                        }
                    }
                    if pushed_new && !full.is_empty() {
                        queue.push((full, depth + 1));
                    }
                }
            }
        }
        seen.into_values().collect()
    }

    pub async fn overview(&self, caller: &Identity) -> BffResult<VecoOverview> {
        if caller.user.is_some() {
            let _ = self
                .call_json("GET", "/api/v1/veco/whoami", caller, None)
                .await;
        }
        let admin_id = self.service_admin_identity(caller);
        let signed_in = caller.user.is_some();

        let (health_res, rad_res, repos_res, orgs_res, users_res, tokens_res, trash_res) = tokio::join!(
            self.call_json("GET", "/api/v1/veco/health", caller, None),
            self.call_json("GET", "/api/v1/veco/rad/status", &admin_id, None),
            self.call_json("GET", "/api/v1/veco/repos", &admin_id, None),
            self.call_json("GET", "/api/v1/veco/orgs", &admin_id, None),
            self.call_json("GET", "/api/v1/veco/users", &admin_id, None),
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
        );

        let health = health_res.unwrap_or_default();
        let rad_val = rad_res.unwrap_or_default();
        let radicle_status = RadicleGlobalStatus {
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
        };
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
        let raw_users: Vec<GitUserSummary> = arr_from(users_res.ok(), "users")
            .into_iter()
            .map(parse_user)
            .collect();
        let is_admin = self.is_veco_admin(caller, &raw_users);

        let mut repos: Vec<GitRepoSummary> = arr_from(repos_res.ok(), "repos")
            .into_iter()
            .map(|r| parse_repo_summary(r, caller.user.as_deref()))
            .filter(|r| can_read_repo(caller, is_admin, r, &orgs))
            .collect();

        let users: Vec<GitUserSummary> = raw_users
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
                created_at: s(&t, "created_at"),
                expires_at: t
                    .get("expires_at")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            })
            .collect();
        let trash = arr_from(trash_res.ok(), "trash")
            .into_iter()
            .map(|t| TrashEntry {
                id: s(&t, "id"),
                full_name: s(&t, "full_name"),
                deleted_at: s(&t, "deleted_at"),
                deleted_by: s(&t, "deleted_by"),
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
        let folders = self.discover_folders(&admin_id, &root_names, &repos).await;

        let mut global_issues: Vec<GlobalIssueItem> = Vec::new();
        let mut global_patches: Vec<GlobalPatchItem> = Vec::new();
        let repo_names: Vec<String> = repos.iter().take(24).map(|r| r.full_name.clone()).collect();
        for chunk in repo_names.chunks(4) {
            let f0 = async {
                if let Some(rn) = chunk.first() {
                    let (i, p) =
                        tokio::join!(self.issues(&admin_id, rn), self.patches(&admin_id, rn),);
                    Some((rn.clone(), i.unwrap_or_default(), p.unwrap_or_default()))
                } else {
                    None
                }
            };
            let f1 = async {
                if let Some(rn) = chunk.get(1) {
                    let (i, p) =
                        tokio::join!(self.issues(&admin_id, rn), self.patches(&admin_id, rn),);
                    Some((rn.clone(), i.unwrap_or_default(), p.unwrap_or_default()))
                } else {
                    None
                }
            };
            let f2 = async {
                if let Some(rn) = chunk.get(2) {
                    let (i, p) =
                        tokio::join!(self.issues(&admin_id, rn), self.patches(&admin_id, rn),);
                    Some((rn.clone(), i.unwrap_or_default(), p.unwrap_or_default()))
                } else {
                    None
                }
            };
            let f3 = async {
                if let Some(rn) = chunk.get(3) {
                    let (i, p) =
                        tokio::join!(self.issues(&admin_id, rn), self.patches(&admin_id, rn),);
                    Some((rn.clone(), i.unwrap_or_default(), p.unwrap_or_default()))
                } else {
                    None
                }
            };
            let (r0, r1, r2, r3) = tokio::join!(f0, f1, f2, f3);
            for item in [r0, r1, r2, r3].into_iter().flatten() {
                let (rn, iss, pat) = item;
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
        }
        global_issues.sort_by(|a, b| b.issue.updated_at.cmp(&a.issue.updated_at));
        global_patches.sort_by(|a, b| b.patch.updated_at.cmp(&a.patch.updated_at));

        let known_hosts = self
            .state_dir
            .as_ref()
            .map(|dir| parse_known_hosts_file(&dir.join("mirror").join("known_hosts")))
            .unwrap_or_default();

        Ok(VecoOverview {
            repos,
            orgs,
            users,
            folders,
            tokens,
            trash,
            issues: global_issues,
            patches: global_patches,
            known_hosts,
            radicle_online,
            radicle_status,
            readyz,
        })
    }

    pub async fn repo_summary(&self, caller: &Identity, repo: &str) -> BffResult<GitRepoSummary> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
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
        Ok(summary)
    }

    pub async fn create_repo(
        &self,
        caller: &Identity,
        req: &CreateRepoReq,
    ) -> BffResult<ActionResult> {
        let full_path = format!(
            "{}/{}",
            req.owner.trim_matches('/'),
            req.name.trim_matches('/')
        );
        let body = serde_json::json!({
            "path": full_path,
            "description": req.description,
            "private": req.private,
        });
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
        match self.call_json("POST", &path, caller, Some(&body)).await {
            Ok(_) => {
                self.cache.invalidate_all();
                Ok(ActionResult {
                    ok: true,
                    message: format!("organization {org} updated"),
                    redirect: None,
                })
            }
            Err(_) => Err(BffError::bad_request(
                "Update organization metadata with veco org",
            )),
        }
    }

    pub async fn delete_org(&self, caller: &Identity, org: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/orgs/{}", encode_segment(org));
        match self.call_json("DELETE", &path, caller, None).await {
            Ok(_) => {
                self.cache.invalidate_all();
                Ok(ActionResult {
                    ok: true,
                    message: format!("organization {org} deleted"),
                    redirect: None,
                })
            }
            Err(_) => Err(BffError::bad_request(
                "Remove empty organizations with veco org rm",
            )),
        }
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

    pub async fn fork_repo(&self, caller: &Identity, repo: &str) -> BffResult<ActionResult> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let name = repo.rsplit('/').next().unwrap_or(repo);
        let dst = format!("{user}/{name}");
        let path = format!("/api/v1/veco/repo/{}/-/fork", encode_path_segments(repo));
        let body = serde_json::json!({ "dst": dst });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("forked to {dst}"),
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

        let readme_entry = entries.iter().find(|e| {
            e.kind != "tree"
                && matches!(
                    e.name.to_ascii_lowercase().as_str(),
                    "readme.md" | "readme.markdown" | "readme" | "readme.txt" | "readme.rst"
                )
        });
        let (readme_name, readme_html) = if let Some(readme) = readme_entry {
            let html = self
                .blob(caller, repo, Some(r), &readme.path)
                .await
                .ok()
                .and_then(|b| {
                    b.markdown_html.or_else(|| {
                        b.raw_text
                            .map(|t| format!("<pre>{}</pre>", html_escape(&t)))
                    })
                });
            (Some(readme.name.clone()), html)
        } else {
            (None, None)
        };

        Ok(RepoTreeView {
            repo: repo.to_owned(),
            git_ref: r.to_owned(),
            path: subpath.to_owned(),
            entries,
            latest_commit,
            readme_name,
            readme_html,
        })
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
            let low = file_path.to_ascii_lowercase();
            if low.ends_with(".md") || low.ends_with(".markdown") {
                (
                    Some(render_markdown_safe(text)),
                    Some(highlight_code_html(file_path, text)),
                )
            } else {
                (None, Some(highlight_code_html(file_path, text)))
            }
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
            let batch: Vec<(String, usize)> = queue.drain(..queue.len().min(4)).collect();
            let fetch_dir = |item: Option<(String, usize)>| async move {
                let Some((dir, depth)) = item else {
                    return (Vec::new(), 0);
                };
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
            };
            let (r0, r1, r2, r3) = tokio::join!(
                fetch_dir(batch.first().cloned()),
                fetch_dir(batch.get(1).cloned()),
                fetch_dir(batch.get(2).cloned()),
                fetch_dir(batch.get(3).cloned()),
            );
            for (entries, depth) in [r0, r1, r2, r3] {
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
        let candidates = [
            ("book/book.toml", "book/src"),
            ("docs/docs.toml", "docs"),
            ("wiki/wiki.toml", "wiki"),
        ];
        let mut detected: Option<RepoBook> = None;
        for (manifest_path, default_src) in candidates {
            let Ok(manifest_blob) = self.blob(caller, repo, Some(r), manifest_path).await else {
                continue;
            };
            let Some(manifest_text) = manifest_blob.raw_text else {
                continue;
            };
            let manifest_dir = manifest_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let title = parse_simple_toml_string(&manifest_text, "title")
                .unwrap_or_else(|| "Documentation".to_owned());
            let src_dir = parse_simple_toml_string(&manifest_text, "src")
                .map(|s| join_posix(manifest_dir, &s))
                .unwrap_or_else(|| default_src.to_owned());
            let summary_name = parse_simple_toml_string(&manifest_text, "summary")
                .unwrap_or_else(|| "SUMMARY.md".to_owned());
            let summary_path = join_posix(&src_dir, &summary_name);
            let Ok(summary_blob) = self.blob(caller, repo, Some(r), &summary_path).await else {
                continue;
            };
            let Some(summary_text) = summary_blob.raw_text else {
                continue;
            };
            let items = parse_summary_md(&summary_text, &src_dir);
            let mut flat = Vec::new();
            flatten_book_items(&items, 0, &mut flat);
            if !items.is_empty() && !flat.is_empty() {
                detected = Some(RepoBook {
                    title,
                    manifest_path: manifest_path.to_owned(),
                    src_dir,
                    items,
                    flat,
                });
                break;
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
        let blob = self.blob(caller, repo, git_ref, &entry.path).await?;
        let html = blob
            .markdown_html
            .or_else(|| blob.raw_text.map(|t| render_markdown_safe(&t)))
            .unwrap_or_default();
        Ok(RepoBookChapter {
            slug: entry.slug.clone(),
            title: entry.title.clone(),
            path: entry.path.clone(),
            html,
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
        let (base_res, head_res) = tokio::join!(
            self.commits(caller, repo, Some(base)),
            self.commits(caller, repo, Some(head)),
        );
        let base_commits = base_res.unwrap_or_default();
        let head_commits = head_res.unwrap_or_default();
        let base_shas: HashSet<String> = base_commits.into_iter().map(|c| c.sha).collect();
        let unique_commits: Vec<GitCommitItem> = head_commits
            .into_iter()
            .filter(|c| !base_shas.contains(&c.sha))
            .collect();

        let mut combined_diff = String::new();
        for c in unique_commits.iter().take(15) {
            if let Ok(detail) = self.commit_detail(caller, repo, &c.sha).await
                && let Some(d) = detail.diff
                && !d.trim().is_empty()
            {
                if !combined_diff.is_empty() {
                    combined_diff.push('\n');
                }
                combined_diff.push_str(&d);
            }
        }
        let files = split_unified_diff(&combined_diff);
        Ok(CompareResult {
            base: base.to_owned(),
            head: head.to_owned(),
            commits: unique_commits,
            files,
            diff: combined_diff,
        })
    }

    pub async fn branches_info(&self, caller: &Identity, repo: &str) -> BffResult<Vec<BranchInfo>> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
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
        for chunk in others.chunks(4) {
            let load_one = |name: Option<String>| async move {
                let b = name?;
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
                Some(BranchInfo {
                    name: b,
                    is_default: false,
                    ahead,
                    behind,
                    last_commit: cs.into_iter().next(),
                })
            };
            let (b0, b1, b2, b3) = tokio::join!(
                load_one(chunk.first().cloned()),
                load_one(chunk.get(1).cloned()),
                load_one(chunk.get(2).cloned()),
                load_one(chunk.get(3).cloned()),
            );
            for item in [b0, b1, b2, b3].into_iter().flatten() {
                out.push(item);
            }
        }
        Ok(out)
    }

    pub async fn commits(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<Vec<GitCommitItem>> {
        let r = git_ref.unwrap_or("HEAD");
        let path = format!(
            "/api/v1/veco/repo/{}/-/commits?rev={}&limit=50",
            encode_path_segments(repo),
            encode_segment(r)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "commits")
            .into_iter()
            .map(parse_commit)
            .collect())
    }

    pub async fn commit_detail(
        &self,
        caller: &Identity,
        repo: &str,
        sha: &str,
    ) -> BffResult<GitCommitItem> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/commit/{}",
            encode_path_segments(repo),
            encode_segment(sha)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_commit(val))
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
        Ok(arr_from(Some(val), "lines")
            .into_iter()
            .enumerate()
            .map(|(i, l)| BlameLine {
                line_no: l
                    .get("line_no")
                    .and_then(|n| n.as_u64())
                    .unwrap_or(i as u64 + 1) as u32,
                sha: s(&l, "sha"),
                author: s(&l, "author"),
                date: s(&l, "date"),
                content: s(&l, "content"),
            })
            .collect())
    }

    pub async fn issues(&self, caller: &Identity, repo: &str) -> BffResult<Vec<GitIssue>> {
        let path = format!("/api/v1/veco/repo/{}/-/issues", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "issues")
            .into_iter()
            .map(|i| {
                let body = {
                    let b = s(&i, "body");
                    if b.is_empty() {
                        s(&i, "description")
                    } else {
                        b
                    }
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
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                GitIssue {
                    id: s(&i, "id"),
                    number: i.get("number").and_then(|n| n.as_u64()).unwrap_or(0),
                    title: s(&i, "title"),
                    body_html: Some(render_markdown_safe(&body)),
                    body,
                    state: s(&i, "state"),
                    author: s(&i, "author"),
                    labels: s_arr(i.get("labels")),
                    assignees: s_arr(i.get("assignees")),
                    comments,
                    created_at: s(&i, "created_at"),
                    updated_at: s(&i, "updated_at"),
                }
            })
            .collect())
    }

    pub async fn create_issue(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateIssueReq,
    ) -> BffResult<ActionResult> {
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/issues/state",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "state": req.state });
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
        let enc = encode_path_segments(repo);
        if let Some(title) = &req.title {
            let path = format!("/api/v1/veco/repo/{enc}/-/issues/edit");
            let body = serde_json::json!({ "id": req.id, "title": title });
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

    pub async fn patches(&self, caller: &Identity, repo: &str) -> BffResult<Vec<GitPatch>> {
        let enc = encode_path_segments(repo);
        let path = format!("/api/v1/veco/repo/{enc}/-/patches");
        let sum_path = format!("/api/v1/veco/repo/{enc}/-/summary");
        let (val_res, sum_res) = tokio::join!(
            self.call_json("GET", &path, caller, None),
            self.call_json("GET", &sum_path, caller, None),
        );
        let val = val_res?;
        let repo_checks = sum_res
            .ok()
            .map(|sv| parse_ci_statuses(&sv))
            .unwrap_or_default();
        Ok(arr_from(Some(val), "patches")
            .into_iter()
            .map(|p| {
                let raw_state = s(&p, "state");
                let state = match raw_state.as_str() {
                    "merged" => "merged".to_owned(),
                    "archived" | "closed" => "closed".to_owned(),
                    _ => "open".to_owned(),
                };
                let body = {
                    let b = s(&p, "body");
                    if b.is_empty() {
                        s(&p, "description")
                    } else {
                        b
                    }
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
                                    "reject" | "changes_requested" => {
                                        "changes_requested".to_owned()
                                    }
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
                                    created_at: s(r, "created_at"),
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let mut comments: Vec<IssueComment> = Vec::new();
                if let Some(arr) = p.get("comments").and_then(|a| a.as_array()) {
                    for c in arr {
                        let cb = s(c, "body");
                        if let Some(loc) = c.get("location").and_then(|l| l.as_object()) {
                            let fp = loc
                                .get("file_path")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned);
                            let ln = loc.get("line").and_then(|v| v.as_u64()).map(|n| n as u32);
                            reviews.push(PatchReview {
                                id: s(c, "id"),
                                author: s(c, "author"),
                                verdict: "comment".to_owned(),
                                body_html: Some(render_markdown_safe(&cb)),
                                body: cb,
                                path: fp,
                                line: ln,
                                created_at: s(c, "created_at"),
                            });
                        } else {
                            comments.push(IssueComment {
                                id: s(c, "id"),
                                author: s(c, "author"),
                                body_html: Some(render_markdown_safe(&cb)),
                                body: cb,
                                created_at: s(c, "created_at"),
                            });
                        }
                    }
                }

                let mut checks = parse_ci_statuses(&p);
                if checks.is_empty() {
                    checks = repo_checks.clone();
                }

                GitPatch {
                    id: s(&p, "id"),
                    number: p.get("number").and_then(|n| n.as_u64()).unwrap_or(0),
                    title: s(&p, "title"),
                    body_html: Some(render_markdown_safe(&body)),
                    body,
                    mergeable: p
                        .get("mergeable")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(state == "open"),
                    state,
                    author: s(&p, "author"),
                    head_branch: s(&p, "head_branch"),
                    base_branch: s(&p, "base_branch"),
                    labels: s_arr(p.get("labels")),
                    reviews,
                    comments,
                    checks,
                    files: p
                        .get("files")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|f| PatchFileDiff {
                                    path: s(f, "path"),
                                    status: s(f, "status"),
                                    additions: f
                                        .get("additions")
                                        .and_then(|n| n.as_u64())
                                        .unwrap_or(0)
                                        as u32,
                                    deletions: f
                                        .get("deletions")
                                        .and_then(|n| n.as_u64())
                                        .unwrap_or(0)
                                        as u32,
                                    patch: s(f, "patch"),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    created_at: s(&p, "created_at"),
                    updated_at: s(&p, "updated_at"),
                }
            })
            .collect())
    }

    pub async fn create_patch(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreatePatchReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/patches", encode_path_segments(repo));
        let body = serde_json::json!({
            "title": req.title,
            "body": req.body,
            "head": req.head_branch,
            "base": req.base_branch,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "patch opened".to_owned(),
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
        if let Some(fp) = &req.path
            && !fp.trim().is_empty()
        {
            let path = format!("/api/v1/veco/repo/{enc}/-/patches/comment");
            let body = serde_json::json!({
                "id": req.id,
                "body": req.body,
                "file_path": fp,
                "line": req.line.unwrap_or(1),
            });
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/patches/merge",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "id": req.id, "strategy": req.strategy });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "patch merged".to_owned(),
            redirect: None,
        })
    }

    pub async fn set_patch_state(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SetStateReq,
    ) -> BffResult<ActionResult> {
        let upstream_state = if req.state == "closed" || req.state == "archived" {
            "archived"
        } else {
            "open"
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/releases",
            encode_path_segments(repo)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "releases")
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
                    published_at: {
                        let p = s(&r, "published_at");
                        if p.is_empty() { s(&r, "created_at") } else { p }
                    },
                    assets: r
                        .get("assets")
                        .or_else(|| r.get("links"))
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
                }
            })
            .collect())
    }

    pub async fn create_release(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateReleaseReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/release", encode_path_segments(repo));
        let body = serde_json::json!({
            "tag": req.tag_name,
            "title": req.title,
            "body": req.body,
        });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("release {} published", req.tag_name),
            redirect: None,
        })
    }

    pub async fn delete_release(
        &self,
        caller: &Identity,
        repo: &str,
        tag: &str,
    ) -> BffResult<ActionResult> {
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/releases/{}/assets?name={}",
            encode_path_segments(repo),
            encode_segment(tag),
            encode_segment(filename)
        );
        let _ = self
            .call(
                "POST",
                &path,
                caller,
                Some(bytes),
                Some("application/octet-stream"),
            )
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
    ) -> BffResult<Bytes> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/releases/{}/assets/{}",
            encode_path_segments(repo),
            encode_segment(tag),
            encode_segment(filename)
        );
        self.call_bytes("GET", &path, caller, None, None).await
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
            pages.push(WikiPage {
                slug,
                title,
                html: Some(render_markdown_safe(&content)),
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
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "mirror sync triggered".to_owned(),
            redirect: None,
        })
    }

    pub async fn radicle(&self, caller: &Identity, repo: &str) -> BffResult<RadicleRepoState> {
        let enc = encode_path_segments(repo);
        let sum_path = format!("/api/v1/veco/repo/{enc}/-/summary");
        let admin_id = self.service_admin_identity(caller);
        let (sum_res, status_res) = tokio::join!(
            self.call_json("GET", &sum_path, caller, None),
            self.call_json("GET", "/api/v1/veco/rad/status", &admin_id, None),
        );
        let sum = sum_res.unwrap_or_default();
        let rec = sum.get("repo").unwrap_or(&sum);
        let rad = rec.get("radicle");
        let global = status_res.unwrap_or_default();
        let published = rad
            .and_then(|r| r.get("published"))
            .and_then(|b| b.as_bool())
            .unwrap_or(false);
        let rid = rad
            .and_then(|r| r.get("rid"))
            .or_else(|| rec.get("rid"))
            .and_then(|v| v.as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_owned);
        Ok(RadicleRepoState {
            publish: published,
            scope: rad
                .and_then(|r| r.get("scope"))
                .and_then(|v| v.as_str())
                .filter(|x| !x.is_empty())
                .unwrap_or("all")
                .to_owned(),
            rid,
            published,
            delegates: s_arr(rad.and_then(|r| r.get("delegates"))),
            last_sync_at: rad
                .and_then(|r| r.get("last_sync_at"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            seeds: s_arr(global.get("seeds")),
            node_online: global
                .get("node_online")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
        })
    }

    pub async fn set_radicle_publish(
        &self,
        caller: &Identity,
        repo: &str,
        publish: bool,
        scope: Option<&str>,
    ) -> BffResult<ActionResult> {
        let op = if publish {
            "rad/publish"
        } else {
            "rad/unpublish"
        };
        let path = format!("/api/v1/veco/repo/{}/-/{op}", encode_path_segments(repo));
        let body = match scope {
            Some(sc) if !sc.trim().is_empty() => serde_json::json!({ "scope": sc.trim() }),
            _ => serde_json::json!({}),
        };
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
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
        let body = serde_json::json!({ "url": req.url.trim(), "events": events });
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

    pub async fn replay_webhook(
        &self,
        caller: &Identity,
        repo: &str,
        hook_id: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/webhooks/{}/replay",
            encode_path_segments(repo),
            encode_segment(hook_id)
        );
        let _ = self.call_json("POST", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("webhook {hook_id} replayed"),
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
        let user = req.username.trim();
        if user.is_empty() {
            return Err(BffError::bad_request("username is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/collaborators",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "username": user, "permission": req.permission });
        match self.call_json("POST", &path, caller, Some(&body)).await {
            Ok(_) => Ok(ActionResult {
                ok: true,
                message: format!("added collaborator {user}"),
                redirect: None,
            }),
            Err(_) => Err(BffError::bad_request(
                "Configure repository access rules in veco ACL policy (/api/v1/veco/acl/policy)",
            )),
        }
    }

    pub async fn remove_collaborator(
        &self,
        caller: &Identity,
        repo: &str,
        username: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/collaborators/{}",
            encode_path_segments(repo),
            encode_segment(username)
        );
        match self.call_json("DELETE", &path, caller, None).await {
            Ok(_) => Ok(ActionResult {
                ok: true,
                message: format!("removed collaborator {username}"),
                redirect: None,
            }),
            Err(_) => Err(BffError::bad_request(
                "Configure repository access rules in veco ACL policy (/api/v1/veco/acl/policy)",
            )),
        }
    }

    pub async fn add_branch_protection(
        &self,
        caller: &Identity,
        repo: &str,
        req: &BranchProtectionReq,
    ) -> BffResult<ActionResult> {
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
        });
        match self.call_json("POST", &path, caller, Some(&body)).await {
            Ok(_) => Ok(ActionResult {
                ok: true,
                message: format!("branch protection '{pattern}' saved"),
                redirect: None,
            }),
            Err(_) => Err(BffError::bad_request(
                "Configure branch protection rules in veco ACL policy (/api/v1/veco/acl/policy)",
            )),
        }
    }

    pub async fn delete_branch_protection(
        &self,
        caller: &Identity,
        repo: &str,
        rule_id: &str,
    ) -> BffResult<ActionResult> {
        let path = format!(
            "/api/v1/veco/repo/{}/-/branch-protections/{}",
            encode_path_segments(repo),
            encode_segment(rule_id)
        );
        match self.call_json("DELETE", &path, caller, None).await {
            Ok(_) => Ok(ActionResult {
                ok: true,
                message: "branch protection removed".to_owned(),
                redirect: None,
            }),
            Err(_) => Err(BffError::bad_request(
                "Configure branch protection rules in veco ACL policy (/api/v1/veco/acl/policy)",
            )),
        }
    }

    pub async fn create_label(
        &self,
        caller: &Identity,
        repo: &str,
        req: &CreateLabelReq,
    ) -> BffResult<ActionResult> {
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
        let _ = self.call_json("POST", &path, caller, Some(&body)).await;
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/labels/{}",
            encode_path_segments(repo),
            encode_segment(name)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await;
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
        let title = req.title.trim();
        if title.is_empty() {
            return Err(BffError::bad_request("milestone title is required"));
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/milestones",
            encode_path_segments(repo)
        );
        let body = serde_json::json!({ "title": title, "due_on": req.due_on });
        let _ = self.call_json("POST", &path, caller, Some(&body)).await;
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/milestones/{}",
            encode_path_segments(repo),
            encode_segment(title)
        );
        let _ = self.call_json("DELETE", &path, caller, None).await;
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
        let path = format!("/api/v1/veco/users/{}", encode_segment(user));
        let body = serde_json::json!({
            "display_name": req.full_name,
            "bio": req.bio,
            "location": req.location,
            "website": req.website,
            "did": req.radicle_did,
        });
        match self.call_json("POST", &path, caller, Some(&body)).await {
            Ok(_) => {
                self.cache.invalidate_all();
                Ok(ActionResult {
                    ok: true,
                    message: "profile updated".to_owned(),
                    redirect: None,
                })
            }
            Err(_) => Err(BffError::bad_request(
                "User profiles are synced from OIDC identity provider",
            )),
        }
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
        if key_id.is_empty() && req.public_key.trim().is_empty() {
            return Err(BffError::bad_request(
                "GPG key ID or public key is required",
            ));
        }
        let path = format!("/api/v1/veco/users/{}/gpg-keys", encode_segment(user));
        let body = serde_json::json!({
            "key_id": key_id,
            "public_key": req.public_key.trim(),
            "email": req.email.trim(),
        });
        match self.call_json("POST", &path, caller, Some(&body)).await {
            Ok(_) => {
                self.cache.invalidate_all();
                Ok(ActionResult {
                    ok: true,
                    message: "GPG key added".to_owned(),
                    redirect: None,
                })
            }
            Err(_) => Err(BffError::bad_request("Add GPG keys via veco user gpg add")),
        }
    }

    pub async fn delete_gpg_key(&self, caller: &Identity, key_id: &str) -> BffResult<ActionResult> {
        let user = caller
            .user
            .as_deref()
            .ok_or_else(|| BffError::unauthorized("sign in required"))?;
        let path = format!(
            "/api/v1/veco/users/{}/gpg-keys/{}",
            encode_segment(user),
            encode_segment(key_id)
        );
        match self.call_json("DELETE", &path, caller, None).await {
            Ok(_) => {
                self.cache.invalidate_all();
                Ok(ActionResult {
                    ok: true,
                    message: "GPG key removed".to_owned(),
                    redirect: None,
                })
            }
            Err(_) => Err(BffError::bad_request(
                "Remove GPG keys via veco user gpg rm",
            )),
        }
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
        match self.call_json("POST", &path, caller, Some(&body)).await {
            Ok(_) => {
                self.cache.invalidate_all();
                Ok(ActionResult {
                    ok: true,
                    message: format!("mirror namespace updated for {owner}"),
                    redirect: None,
                })
            }
            Err(_) => Err(BffError::bad_request(
                "Set user mirror namespaces with: veco mirror namespace <user> <ns>",
            )),
        }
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

    pub async fn search(&self, caller: &Identity, query: &str) -> BffResult<Vec<SearchHit>> {
        let path = format!("/api/v1/veco/search?q={}", encode_segment(query));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "hits")
            .into_iter()
            .map(|h| SearchHit {
                repo: s(&h, "repo"),
                path: s(&h, "path"),
                line_no: h
                    .get("line_no")
                    .or_else(|| h.get("line"))
                    .and_then(|n| n.as_u64())
                    .unwrap_or(1) as u32,
                snippet: s(&h, "snippet"),
            })
            .collect())
    }

    pub async fn restore_trash(&self, caller: &Identity, id: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/trash/{}/restore", encode_segment(id));
        let _ = self.call_json("POST", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("trash item {id} restored"),
            redirect: None,
        })
    }

    pub async fn purge_trash(&self, caller: &Identity, id: &str) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/trash/{}/purge", encode_segment(id));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("trash item {id} permanently purged"),
            redirect: None,
        })
    }

    pub async fn acl_audit(&self, caller: &Identity) -> BffResult<Vec<AclAuditEntry>> {
        let val = self
            .call_json("GET", "/api/v1/veco/acl/audit", caller, None)
            .await?;
        Ok(arr_from(Some(val), "entries")
            .into_iter()
            .map(|e| AclAuditEntry {
                at: s(&e, "at"),
                actor: s(&e, "actor"),
                action: s(&e, "action"),
                resource: s(&e, "resource"),
                allowed: e.get("allowed").and_then(|b| b.as_bool()).unwrap_or(false),
                reason: s(&e, "reason"),
            })
            .collect())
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
            vec!["write".to_owned()]
        } else {
            req.scopes.clone()
        };
        let body = serde_json::json!({ "name": req.name, "scopes": scopes });
        let val = self
            .call_json("POST", "/api/v1/veco/tokens", caller, Some(&body))
            .await?;
        let rec = val.get("record").unwrap_or(&val);
        Ok(CreatedPat {
            id: s(rec, "id"),
            name: req.name.clone(),
            token: s(&val, "token"),
            scopes,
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

    let mut lang_map: BTreeMap<String, u64> = BTreeMap::new();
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
            }
        }
    }

    let (stars, starred) = match rec.get("stars") {
        Some(st) if st.is_array() => {
            let arr = st.as_array().unwrap();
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
        Some(w) if w.is_array() => {
            let arr = w.as_array().unwrap();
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
    let rad = rec.get("radicle");
    let radicle_published = rad
        .and_then(|r| r.get("published"))
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let radicle_rid = rad
        .and_then(|r| r.get("rid"))
        .or_else(|| rec.get("rid"))
        .and_then(|x| x.as_str())
        .filter(|x| !x.is_empty())
        .map(str::to_owned);
    let radicle_delegates = s_arr(rad.and_then(|r| r.get("delegates")));
    let radicle_last_sync = rad
        .and_then(|r| r.get("last_sync_at"))
        .and_then(|x| x.as_str())
        .map(str::to_owned);

    let ci_statuses = parse_ci_statuses(&v);
    let collaborators = parse_collaborators(rec);
    let branch_protections = parse_branch_protections(rec);
    let labels = parse_labels(rec);
    let milestones = parse_milestones(rec);

    GitRepoSummary {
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
        private: rec
            .get("private")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        archived: rec
            .get("archived")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        topics: s_arr(rec.get("topics")),
        languages: compute_language_shares(&lang_map),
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
        updated_at: s(rec, "updated_at"),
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
    let date = {
        let d = s(&v, "date");
        if d.is_empty() {
            s(&v, "authored_at")
        } else {
            d
        }
    };
    GitCommitItem {
        short_sha: sha.chars().take(10).collect(),
        sha,
        branch: s(&v, "branch"),
        message: subject,
        body: full_msg,
        author,
        date,
        verified: v.get("verified").and_then(|b| b.as_bool()).unwrap_or(false),
        files_changed: v.get("files_changed").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        additions: v.get("additions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        deletions: v.get("deletions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        diff: v.get("diff").and_then(|x| x.as_str()).map(str::to_owned),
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
    let root = root_owner_of(&repo.owner);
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
                let (_, done) = stack.pop().unwrap();
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(done);
                } else {
                    roots.push(done);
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
        let Some(after_bullet) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")) else {
            continue;
        };
        let after_bullet = after_bullet.trim_start();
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
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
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
    }

    #[test]
    fn markdown_highlights_fenced_code_blocks() {
        let html = render_markdown_safe("```rust\nfn main() { let x = 42; }\n```");
        assert!(html.contains("hl-kw"));
        assert!(html.contains("hl-num"));
        assert!(html.contains("md-code-wrap"));
    }
}

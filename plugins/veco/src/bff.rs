//! Veco BFF plugin: Unix-socket/HTTP client, lazy per-tab hydration, Markdown sanitization, and syntect highlighting.

use crate::protocol::{
    AclAuditEntry, BlameLine, CreateIssueReq, CreatePatReq, CreatePatchReq, CreateReleaseReq,
    CreateRepoReq, CreatedPat, DoctorReport, GitCommitItem, GitIssue, GitOrgSummary, GitPatch,
    GitRelease, GitRepoSummary, GitUserSummary, MirrorLink, PatchFileDiff, PatchReview,
    RadicleRepoState, ReleaseAsset, RepoBlobView, RepoSettingsView, RepoTreeView, RepoWebhook,
    SaveWikiReq, SearchHit, TrashEntry, TreeEntry, VecoOverview, WikiPage, compute_language_shares,
};
use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, StatusCode},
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
    routes::{decode_percent, encode_path_segments, encode_segment},
};
use http_body_util::{BodyExt, Full};
use hyper::{Request, header};
use hyper_util::rt::TokioIo;
use pulldown_cmark::{Options, Parser, html};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use syntect::{
    highlighting::{Theme, ThemeSet},
    html::highlighted_html_for_string,
    parsing::SyntaxSet,
};
use tokio::net::UnixStream;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static HIGHLIGHT_THEME: OnceLock<Theme> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn highlight_theme() -> &'static Theme {
    HIGHLIGHT_THEME.get_or_init(|| {
        let ts = ThemeSet::load_defaults();
        ts.themes
            .get("base16-ocean.dark")
            .or_else(|| ts.themes.values().next())
            .cloned()
            .expect("default syntect themes")
    })
}

/// Renders Markdown to sanitized HTML using `pulldown-cmark` + `ammonia`.
pub fn render_markdown_safe(src: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    let parser = Parser::new_ext(src, opts);
    let mut raw_html = String::with_capacity(src.len() + 64);
    html::push_html(&mut raw_html, parser);
    ammonia::clean(&raw_html)
}

/// Highlights source code via `syntect` based on filename extension.
pub fn highlight_code_html(filename: &str, code: &str) -> String {
    if code.len() > 256 * 1024 {
        return format!("<pre><code>{}</code></pre>", html_escape(code));
    }
    let ss = syntax_set();
    let ext = filename.rsplit('.').next().unwrap_or("");
    let syntax = ss
        .find_syntax_by_extension(ext)
        .or_else(|| ss.find_syntax_by_token(ext))
        .unwrap_or_else(|| ss.find_syntax_plain_text());
    highlighted_html_for_string(code, ss, syntax, highlight_theme())
        .unwrap_or_else(|_| format!("<pre><code>{}</code></pre>", html_escape(code)))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[derive(Debug, Clone)]
pub struct VecoPluginConfig {
    pub socket_path: Option<PathBuf>,
    pub http_url: Option<String>,
    pub token_file: Option<PathBuf>,
    pub proxy_secret_file: Option<PathBuf>,
    pub cache_ttl_secs: u64,
}

impl Default for VecoPluginConfig {
    fn default() -> Self {
        Self {
            socket_path: Some(PathBuf::from("/var/lib/veco/veco.sock")),
            http_url: None,
            token_file: None,
            proxy_secret_file: None,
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
        let backend = VecoBackend::new(
            http,
            cfg.socket_path,
            cfg.http_url,
            TokenFileLoader::new(cfg.token_file),
            TokenFileLoader::new(cfg.proxy_secret_file),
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
            .route("/bff/v1/veco/repo/{repo}/summary", get(veco_repo_summary))
            .route("/bff/v1/veco/repo/{repo}/tree", get(veco_tree))
            .route("/bff/v1/veco/repo/{repo}/blob", get(veco_blob))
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
                "/bff/v1/veco/repo/{repo}/patches",
                get(veco_patches).post(veco_create_patch),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases",
                get(veco_releases).post(veco_create_release),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/releases/{tag}/assets",
                post(veco_upload_release_asset),
            )
            .route(
                "/bff/v1/veco/repo/{repo}/wiki",
                get(veco_wiki).post(veco_save_wiki),
            )
            .route("/bff/v1/veco/repo/{repo}/mirrors", get(veco_mirrors))
            .route("/bff/v1/veco/repo/{repo}/radicle", get(veco_radicle))
            .route("/bff/v1/veco/repo/{repo}/settings", get(veco_settings))
            .route(
                "/bff/v1/veco/repo/{repo}/webhooks/{hook_id}/replay",
                post(veco_replay_webhook),
            )
            .route("/bff/v1/veco/search", get(veco_search))
            .route("/bff/v1/veco/trash/{id}/restore", post(veco_restore_trash))
            .route("/bff/v1/veco/trash/{id}/purge", delete(veco_purge_trash))
            .route("/bff/v1/veco/acl/audit", get(veco_acl_audit))
            .route("/bff/v1/veco/doctor", get(veco_doctor))
            .route("/bff/v1/veco/tokens", post(veco_create_pat))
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

async fn veco_repo_summary(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<GitRepoSummary>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.repo_summary(&id, &repo).await?))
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

async fn veco_mirrors(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<MirrorLink>>> {
    let id = state.host.identity(&headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.mirrors(&id, &repo).await?))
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

async fn veco_settings(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<RepoSettingsView>> {
    let id = state.host.require_signed_in(&headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.backend.settings(&id, &repo).await?))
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

pub struct VecoBackend {
    http: reqwest::Client,
    socket_path: Option<PathBuf>,
    http_url: Option<String>,
    token: TokenFileLoader,
    proxy_secret: TokenFileLoader,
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
        Self {
            http,
            socket_path,
            http_url: http_url.map(|u| u.trim_end_matches('/').to_owned()),
            token,
            proxy_secret,
            cache,
        }
    }

    pub async fn check_readiness(&self) -> String {
        let anon = Identity::default();
        match self
            .call_json("GET", "/api/v1/veco/health", &anon, None)
            .await
        {
            Ok(val) if val.get("ok").and_then(|v| v.as_bool()).unwrap_or(true) => "ok".to_owned(),
            Ok(_) => "degraded".to_owned(),
            Err(_) => "unreachable".to_owned(),
        }
    }

    /// Calls Veco over Unix-domain socket (or HTTP override) forwarding actual caller identity (never `forceAdmin`).
    async fn call(
        &self,
        method: &str,
        path_and_query: &str,
        caller: &Identity,
        body: Option<Bytes>,
        content_type: Option<&str>,
    ) -> BffResult<String> {
        let mut hdrs: Vec<(String, String)> = Vec::new();
        if let Some(bearer) = self.token.get() {
            hdrs.push(("authorization".to_owned(), format!("Bearer {bearer}")));
        }
        if let Some(secret) = self.proxy_secret.get() {
            hdrs.push(("x-proxy-secret".to_owned(), secret));
        }
        if let Some(user) = caller.user.as_deref().filter(|u| !u.is_empty()) {
            hdrs.push(("x-forwarded-user".to_owned(), user.to_owned()));
            hdrs.push(("x-forwarded-preferred-username".to_owned(), user.to_owned()));
            let groups = caller.roles.iter().cloned().collect::<Vec<_>>().join(",");
            if !groups.is_empty() {
                hdrs.push(("x-forwarded-groups".to_owned(), groups));
            }
        }
        if let Some(ct) = content_type {
            hdrs.push(("content-type".to_owned(), ct.to_owned()));
        }

        if let Some(ref base) = self.http_url {
            let url = format!("{base}{path_and_query}");
            let m = reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| BffError::internal("invalid HTTP method"))?;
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
            let text = res.text().await.unwrap_or_default();
            if !st.is_success() {
                return Err(BffError::from_upstream_response(st, &text));
            }
            return Ok(text);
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
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if !status.is_success() {
            return Err(BffError::from_upstream_response(
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                &text,
            ));
        }
        Ok(text)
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

    pub async fn overview(&self, caller: &Identity) -> BffResult<VecoOverview> {
        let (health_res, repos_res, orgs_res, users_res, trash_res) = tokio::join!(
            self.call_json("GET", "/api/v1/veco/health", caller, None),
            self.call_json("GET", "/api/v1/veco/repos", caller, None),
            self.call_json("GET", "/api/v1/veco/orgs", caller, None),
            self.call_json("GET", "/api/v1/veco/users", caller, None),
            self.call_json("GET", "/api/v1/veco/trash", caller, None),
        );

        let health = health_res.unwrap_or_default();
        let radicle_online = health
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

        let repos = arr_from(repos_res.ok(), "repos")
            .into_iter()
            .map(parse_repo_summary)
            .collect();
        let orgs = arr_from(orgs_res.ok(), "orgs")
            .into_iter()
            .map(|o| {
                let members = o
                    .get("members")
                    .and_then(|a| a.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| {
                                x.as_str().map(str::to_owned).or_else(|| {
                                    x.get("username")
                                        .and_then(|u| u.as_str())
                                        .map(str::to_owned)
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                GitOrgSummary {
                    name: s(&o, "name"),
                    full_name: {
                        let dn = s(&o, "display_name");
                        if dn.is_empty() {
                            s(&o, "full_name")
                        } else {
                            dn
                        }
                    },
                    description: s(&o, "description"),
                    visibility: s(&o, "visibility"),
                    members,
                    teams: Vec::new(),
                }
            })
            .collect();
        let users = arr_from(users_res.ok(), "users")
            .into_iter()
            .map(|u| GitUserSummary {
                username: s(&u, "username"),
                full_name: {
                    let dn = s(&u, "display_name");
                    if dn.is_empty() {
                        s(&u, "full_name")
                    } else {
                        dn
                    }
                },
                email: s(&u, "email"),
                bio: s(&u, "bio"),
                location: s(&u, "location"),
                website: s(&u, "website"),
                is_admin: u.get("is_admin").and_then(|b| b.as_bool()).unwrap_or(false),
                radicle_did: u
                    .get("radicle_did")
                    .or_else(|| u.get("did"))
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                created_at: s(&u, "created_at"),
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

        Ok(VecoOverview {
            repos,
            orgs,
            users,
            trash,
            radicle_online,
            readyz,
        })
    }

    pub async fn repo_summary(&self, caller: &Identity, repo: &str) -> BffResult<GitRepoSummary> {
        if !validate_namespace_path(repo) {
            return Err(BffError::bad_request("invalid repository path"));
        }
        let path = format!("/api/v1/veco/repo/{}/-/summary", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(parse_repo_summary(val))
    }

    pub async fn create_repo(
        &self,
        caller: &Identity,
        req: &CreateRepoReq,
    ) -> BffResult<ActionResult> {
        let body = serde_json::json!({
            "owner": req.owner,
            "name": req.name,
            "description": req.description,
            "private": req.private,
        });
        let _ = self
            .call_json("POST", "/api/v1/veco/repos", caller, Some(&body))
            .await?;
        self.cache.invalidate_all();
        Ok(ActionResult {
            ok: true,
            message: format!("repository {}/{} created", req.owner, req.name),
            redirect: None,
        })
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/tree?ref={}&path={}",
            encode_path_segments(repo),
            encode_segment(r),
            encode_segment(subpath)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
        let entries: Vec<TreeEntry> = arr_from(Some(val.clone()), "entries")
            .into_iter()
            .map(|e| TreeEntry {
                name: s(&e, "name"),
                path: s(&e, "path"),
                kind: s(&e, "kind"),
                size: e.get("size").and_then(|n| n.as_u64()).unwrap_or(0),
                oid: s(&e, "oid"),
            })
            .collect();

        let readme_html = if subpath.is_empty() {
            if let Some(readme) = entries
                .iter()
                .find(|e| e.kind != "tree" && e.name.eq_ignore_ascii_case("README.md"))
            {
                self.blob(caller, repo, Some(r), &readme.path)
                    .await
                    .ok()
                    .and_then(|b| b.markdown_html)
            } else {
                None
            }
        } else {
            None
        };

        Ok(RepoTreeView {
            repo: repo.to_owned(),
            git_ref: r.to_owned(),
            path: subpath.to_owned(),
            entries,
            readme_html,
        })
    }

    /// Loads a file blob with cached Markdown rendering (`pulldown-cmark` + `ammonia`) or `syntect` highlighting.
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
        let cache_key = format!("veco:blob:{repo}:{r}:{file_path}");
        if let Some(cached) = self.cache.get_json::<RepoBlobView>(&cache_key).await {
            return Ok(cached);
        }
        let path = format!(
            "/api/v1/veco/repo/{}/-/blob?ref={}&path={}",
            encode_path_segments(repo),
            encode_segment(r),
            encode_segment(file_path)
        );
        let val = self.call_json("GET", &path, caller, None).await?;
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
            if file_path.to_ascii_lowercase().ends_with(".md") {
                (Some(render_markdown_safe(text)), None)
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
        };
        self.cache.put_json(cache_key, &view).await;
        Ok(view)
    }

    pub async fn commits(
        &self,
        caller: &Identity,
        repo: &str,
        git_ref: Option<&str>,
    ) -> BffResult<Vec<GitCommitItem>> {
        let r = git_ref.unwrap_or("HEAD");
        let path = format!(
            "/api/v1/veco/repo/{}/-/commits?ref={}",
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
            "/api/v1/veco/repo/{}/-/blame?ref={}&path={}",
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
                GitIssue {
                    number: i.get("number").and_then(|n| n.as_u64()).unwrap_or(0),
                    title: s(&i, "title"),
                    body_html: Some(render_markdown_safe(&body)),
                    body,
                    state: s(&i, "state"),
                    author: s(&i, "author"),
                    labels: s_arr(i.get("labels")),
                    comments: Vec::new(),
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
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "issue opened".to_owned(),
            redirect: None,
        })
    }

    pub async fn patches(&self, caller: &Identity, repo: &str) -> BffResult<Vec<GitPatch>> {
        let path = format!("/api/v1/veco/repo/{}/-/patches", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "patches")
            .into_iter()
            .map(|p| GitPatch {
                number: p.get("number").and_then(|n| n.as_u64()).unwrap_or(0),
                title: s(&p, "title"),
                body: {
                    let b = s(&p, "body");
                    if b.is_empty() {
                        s(&p, "description")
                    } else {
                        b
                    }
                },
                state: s(&p, "state"),
                author: s(&p, "author"),
                head_branch: s(&p, "head_branch"),
                base_branch: s(&p, "base_branch"),
                mergeable: p.get("mergeable").and_then(|b| b.as_bool()).unwrap_or(true),
                reviews: p
                    .get("reviews")
                    .and_then(|a| a.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|r| PatchReview {
                                id: s(r, "id"),
                                author: {
                                    let a = s(r, "author");
                                    if a.is_empty() { s(r, "reviewer") } else { a }
                                },
                                verdict: s(r, "verdict"),
                                body: {
                                    let b = s(r, "body");
                                    if b.is_empty() { s(r, "summary") } else { b }
                                },
                                created_at: s(r, "created_at"),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                files: p
                    .get("files")
                    .and_then(|a| a.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|f| PatchFileDiff {
                                path: s(f, "path"),
                                status: s(f, "status"),
                                additions: f.get("additions").and_then(|n| n.as_u64()).unwrap_or(0)
                                    as u32,
                                deletions: f.get("deletions").and_then(|n| n.as_u64()).unwrap_or(0)
                                    as u32,
                                patch: s(f, "patch"),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                created_at: s(&p, "created_at"),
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
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: "patch opened".to_owned(),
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
                GitRelease {
                    id: s(&r, "id"),
                    tag_name: tag.clone(),
                    title: s(&r, "title"),
                    body_html: Some(render_markdown_safe(&body)),
                    body,
                    draft: r.get("draft").and_then(|b| b.as_bool()).unwrap_or(false),
                    prerelease: r
                        .get("prerelease")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false),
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
                                .map(|a| {
                                    let name = s(a, "name");
                                    ReleaseAsset {
                                        id: s(a, "id"),
                                        download_url: format!(
                                            "/api/v1/veco/repo/{}/-/releases/{}/assets/{}",
                                            encode_path_segments(repo),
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
        let path = format!(
            "/api/v1/veco/repo/{}/-/releases",
            encode_path_segments(repo)
        );
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("release {} published", req.tag_name),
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

    pub async fn wiki(&self, caller: &Identity, repo: &str) -> BffResult<Vec<WikiPage>> {
        let path = format!("/api/v1/veco/repo/{}/-/wiki", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "pages")
            .into_iter()
            .map(|w| {
                let content = s(&w, "content");
                WikiPage {
                    slug: s(&w, "slug"),
                    title: s(&w, "title"),
                    html: Some(render_markdown_safe(&content)),
                    content,
                    updated_by: s(&w, "updated_by"),
                    updated_at: s(&w, "updated_at"),
                }
            })
            .collect())
    }

    pub async fn save_wiki(
        &self,
        caller: &Identity,
        repo: &str,
        req: &SaveWikiReq,
    ) -> BffResult<ActionResult> {
        let path = format!("/api/v1/veco/repo/{}/-/wiki", encode_path_segments(repo));
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        let _ = self.call_json("POST", &path, caller, Some(&body)).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("wiki page '{}' saved", req.slug),
            redirect: None,
        })
    }

    pub async fn mirrors(&self, caller: &Identity, repo: &str) -> BffResult<Vec<MirrorLink>> {
        let path = format!("/api/v1/veco/repo/{}/-/mirrors", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(arr_from(Some(val), "mirrors")
            .into_iter()
            .map(|m| MirrorLink {
                url: {
                    let u = s(&m, "url");
                    if u.is_empty() { s(&m, "remote_url") } else { u }
                },
                mode: {
                    let md = s(&m, "mode");
                    if md.is_empty() {
                        s(&m, "direction").replace('_', "-")
                    } else {
                        md
                    }
                },
                status: {
                    let st = s(&m, "status");
                    if st.is_empty() {
                        let raw = s(&m, "state");
                        if raw == "synced" {
                            "ok".to_owned()
                        } else {
                            raw
                        }
                    } else {
                        st
                    }
                },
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
            })
            .collect())
    }

    pub async fn radicle(&self, caller: &Identity, repo: &str) -> BffResult<RadicleRepoState> {
        let path = format!("/api/v1/veco/repo/{}/-/radicle", encode_path_segments(repo));
        let val = self.call_json("GET", &path, caller, None).await?;
        Ok(RadicleRepoState {
            publish: val
                .get("publish")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            scope: s(&val, "scope"),
            rid: val.get("rid").and_then(|v| v.as_str()).map(str::to_owned),
            published: val
                .get("published")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            seeds: s_arr(val.get("seeds")),
            node_online: val
                .get("node_online")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
        })
    }

    pub async fn settings(&self, caller: &Identity, repo: &str) -> BffResult<RepoSettingsView> {
        let hook_path = format!(
            "/api/v1/veco/repo/{}/-/webhooks",
            encode_path_segments(repo)
        );
        let val = self
            .call_json("GET", &hook_path, caller, None)
            .await
            .unwrap_or_default();
        let webhooks = arr_from(Some(val), "webhooks")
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
        Ok(RepoSettingsView {
            webhooks,
            deploy_keys: Vec::new(),
            archived: false,
            private: false,
            default_branch: "main".to_owned(),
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
            vec!["repo:read".to_owned()]
        } else {
            req.scopes.clone()
        };
        let body = serde_json::json!({ "name": req.name, "scopes": scopes });
        let val = self
            .call_json("POST", "/api/v1/veco/tokens", caller, Some(&body))
            .await?;
        Ok(CreatedPat {
            id: s(&val, "id"),
            name: req.name.clone(),
            token: s(&val, "token"),
            scopes,
        })
    }

    pub async fn list_ssh_keys(&self, caller: &Identity) -> BffResult<Vec<SshKeyItem>> {
        let val = self
            .call_json("GET", "/api/v1/auth/ssh-keys", caller, None)
            .await?;
        Ok(arr_from(Some(val), "keys")
            .into_iter()
            .map(|k| SshKeyItem {
                id: s(&k, "id"),
                title: s(&k, "title"),
                fingerprint: s(&k, "fingerprint"),
                key_type: s(&k, "key_type"),
                public_key: k
                    .get("public_key")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                created_at: k
                    .get("created_at")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                last_used_at: k
                    .get("last_used_at")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            })
            .collect())
    }

    pub async fn add_ssh_key(
        &self,
        caller: &Identity,
        req: &CreateSshKeyReq,
    ) -> BffResult<SshKeyItem> {
        let body = serde_json::json!({ "title": req.title, "public_key": req.public_key });
        let val = self
            .call_json("POST", "/api/v1/auth/ssh-keys", caller, Some(&body))
            .await?;
        Ok(SshKeyItem {
            id: s(&val, "id"),
            title: req.title.clone(),
            fingerprint: s(&val, "fingerprint"),
            key_type: s(&val, "key_type"),
            public_key: Some(req.public_key.clone()),
            created_at: val
                .get("created_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            last_used_at: None,
        })
    }

    pub async fn delete_ssh_key(&self, caller: &Identity, id: &str) -> BffResult<()> {
        let path = format!("/api/v1/auth/ssh-keys/{}", encode_segment(id));
        let _ = self.call_json("DELETE", &path, caller, None).await?;
        Ok(())
    }
}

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

fn parse_repo_summary(v: serde_json::Value) -> GitRepoSummary {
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

    let stars = rec
        .get("stars")
        .map(|st| {
            st.as_u64()
                .or_else(|| st.as_array().map(|a| a.len() as u64))
                .unwrap_or(0)
        })
        .unwrap_or(0);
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
    let starred = rec
        .get("starred")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let mirrors_count = rec
        .get("mirrors")
        .or_else(|| rec.get("mirror_links"))
        .and_then(|a| a.as_array())
        .map(|a| a.len() as u32)
        .unwrap_or(0);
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

    GitRepoSummary {
        owner,
        name,
        full_name,
        description: s(rec, "description"),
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
        forks,
        patches_count,
        issues_count,
        starred,
        mirrors_count,
        radicle_published,
        radicle_rid,
        updated_at: s(rec, "updated_at"),
    }
}

fn parse_commit(v: serde_json::Value) -> GitCommitItem {
    let sha = {
        let a = s(&v, "sha");
        if a.is_empty() { s(&v, "oid") } else { a }
    };
    let message = {
        let m = s(&v, "subject");
        if m.is_empty() { s(&v, "message") } else { m }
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
        short_sha: sha.chars().take(8).collect(),
        sha,
        message,
        author,
        date,
        verified: v.get("verified").and_then(|b| b.as_bool()).unwrap_or(false),
        files_changed: v.get("files_changed").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        additions: v.get("additions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        deletions: v.get("deletions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        diff: v.get("diff").and_then(|x| x.as_str()).map(str::to_owned),
    }
}

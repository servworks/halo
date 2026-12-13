//! Pooled Unix-socket / HTTP Veco client with lazy per-tab hydration, Markdown, and syntect highlighting.

use crate::cache::{BffCache, TokenFileLoader};
use crate::error::{BffError, BffResult};
use axum::http::StatusCode;
use bytes::Bytes;
use halo_core::format::{compute_language_shares, validate_namespace_path};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, ReadyzInfo, SshKeyItem,
    routes::{encode_path_segments, encode_segment},
    veco::{
        AclAuditEntry, BlameLine, CreateIssueReq, CreatePatReq, CreatePatchReq, CreateReleaseReq,
        CreateRepoReq, CreatedPat, DoctorReport, GitCommitItem, GitIssue, GitOrgSummary, GitPatch,
        GitRelease, GitRepoSummary, GitUserSummary, MirrorLink, PatchFileDiff, PatchReview,
        RadicleRepoState, ReleaseAsset, RepoBlobView, RepoSettingsView, RepoTreeView, RepoWebhook,
        SaveWikiReq, SearchHit, TrashEntry, TreeEntry, VecoOverview, WikiPage,
    },
};
use http_body_util::{BodyExt, Full};
use hyper::{Request, header};
use hyper_util::rt::TokioIo;
use pulldown_cmark::{Options, Parser, html};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;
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
            .map(|o| GitOrgSummary {
                name: s(&o, "name"),
                full_name: s(&o, "full_name"),
                description: s(&o, "description"),
                visibility: s(&o, "visibility"),
                members: s_arr(o.get("members")),
                teams: Vec::new(),
            })
            .collect();
        let users = arr_from(users_res.ok(), "users")
            .into_iter()
            .map(|u| GitUserSummary {
                username: s(&u, "username"),
                full_name: s(&u, "full_name"),
                email: s(&u, "email"),
                is_admin: u.get("is_admin").and_then(|b| b.as_bool()).unwrap_or(false),
                radicle_did: u
                    .get("radicle_did")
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
                let body = s(&i, "body");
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
                body: s(&p, "body"),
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
                                author: s(r, "author"),
                                verdict: s(r, "verdict"),
                                body: s(r, "body"),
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
                let tag = s(&r, "tag_name");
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
                    published_at: s(&r, "published_at"),
                    assets: r
                        .get("assets")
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
                url: s(&m, "url"),
                mode: s(&m, "mode"),
                status: s(&m, "status"),
                message: s(&m, "message"),
                last_sync: m
                    .get("last_sync")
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
    let owner = s(&v, "owner");
    let name = s(&v, "name");
    let full_name = v
        .get("full_name")
        .and_then(|x| x.as_str())
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{owner}/{name}"));
    let lang_map: BTreeMap<String, u64> = v
        .get("languages")
        .and_then(|l| l.as_object())
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, val)| val.as_u64().map(|n| (k.clone(), n)))
                .collect()
        })
        .unwrap_or_default();
    GitRepoSummary {
        owner,
        name,
        full_name,
        description: s(&v, "description"),
        default_branch: v
            .get("default_branch")
            .and_then(|x| x.as_str())
            .filter(|x| !x.is_empty())
            .unwrap_or("main")
            .to_owned(),
        private: v.get("private").and_then(|b| b.as_bool()).unwrap_or(false),
        archived: v.get("archived").and_then(|b| b.as_bool()).unwrap_or(false),
        topics: s_arr(v.get("topics")),
        languages: compute_language_shares(&lang_map),
        branches: s_arr(v.get("branches")),
        tags: s_arr(v.get("tags")),
        updated_at: s(&v, "updated_at"),
    }
}

fn parse_commit(v: serde_json::Value) -> GitCommitItem {
    let sha = s(&v, "sha");
    GitCommitItem {
        short_sha: sha.chars().take(8).collect(),
        sha,
        message: s(&v, "message"),
        author: s(&v, "author"),
        date: s(&v, "date"),
        verified: v.get("verified").and_then(|b| b.as_bool()).unwrap_or(false),
        files_changed: v.get("files_changed").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        additions: v.get("additions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        deletions: v.get("deletions").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        diff: v.get("diff").and_then(|x| x.as_str()).map(str::to_owned),
    }
}

//! Cast BFF plugin: pooled HTTP client, base64-decoding SSE log proxy, %2F-safe nested repos, and builder APIs.

use crate::protocol::{
    ArtifactItem, BuilderInput, BuilderSummary, BuildersState, CapabilityRecord, CastOverview,
    EvalWarning, JobDetail, JobPublication, LogStreamEvent, PutSecretReq, RepoSummary, RunDetail,
    RunSummary, RunTrigger, SecretStatus, SetSystemReq, SystemAssignment, TriggerRunReq,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{
        IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::{delete, get, post, put},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::StreamExt;
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    env_cred_or_path, env_str, proxy_add_ssh_key, proxy_delete_ssh_key, proxy_list_ssh_keys,
    send_json_with_token, send_text_with_token,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, ReadyzInfo, SshKeyItem,
    routes::{encode_path_segments, encode_segment},
};
use reqwest::Method;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct CastPluginConfig {
    pub url: String,
    pub host: Option<String>,
    pub token_file: Option<PathBuf>,
    pub cache_ttl_secs: u64,
}

impl Default for CastPluginConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8085".to_owned(),
            host: None,
            token_file: None,
            cache_ttl_secs: 3,
        }
    }
}

impl CastPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = env_str("CAST_URL") {
            cfg.url = v;
        }
        cfg.host = env_str("CAST_HOST");
        cfg.token_file = env_cred_or_path("CAST_TOKEN_FILE", "cast-token");
        if let Some(v) = env_str("HALO_CACHE_TTL_SECS")
            && let Ok(secs) = v.parse::<u64>()
        {
            cfg.cache_ttl_secs = secs;
        }
        cfg
    }
}

pub struct CastPlugin {
    backend: Arc<CastBackend>,
}

impl CastPlugin {
    pub fn new(cfg: CastPluginConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let cache = BffCache::new(Duration::from_secs(cfg.cache_ttl_secs.max(1)), 512);
        let backend = CastBackend::new(
            http,
            cfg.url,
            cfg.host,
            TokenFileLoader::new(cfg.token_file),
            cache,
        );
        Self {
            backend: Arc::new(backend),
        }
    }

    pub fn from_env() -> Self {
        Self::new(CastPluginConfig::from_env())
    }

    pub fn backend(&self) -> &CastBackend {
        &self.backend
    }
}

struct CastRouteState {
    host: Arc<BffHost>,
    backend: Arc<CastBackend>,
}

impl HaloBffPlugin for CastPlugin {
    fn id(&self) -> &'static str {
        "cast"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let state = Arc::new(CastRouteState {
            host,
            backend: Arc::clone(&self.backend),
        });
        Ok(Router::new()
            .route("/bff/v1/cast/overview", get(cast_overview))
            .route("/bff/v1/cast/runs/trigger", post(cast_trigger_run))
            .route("/bff/v1/cast/runs/{id}", get(cast_run_detail))
            .route("/bff/v1/cast/runs/{id}/cancel", post(cast_cancel_run))
            .route("/bff/v1/cast/runs/{id}/restart", post(cast_restart_run))
            .route(
                "/bff/v1/cast/runs/{id}/log/stream",
                get(cast_run_log_stream),
            )
            .route("/bff/v1/cast/jobs/{id}/restart", post(cast_restart_job))
            .route("/bff/v1/cast/jobs/{id}/log", get(cast_job_log))
            .route(
                "/bff/v1/cast/jobs/{id}/log/stream",
                get(cast_job_log_stream),
            )
            .route(
                "/bff/v1/cast/publications/{id}/retry",
                post(cast_retry_publication),
            )
            .route(
                "/bff/v1/cast/builders",
                get(cast_builders).post(cast_save_builder),
            )
            .route("/bff/v1/cast/builders/{name}", delete(cast_delete_builder))
            .route(
                "/bff/v1/cast/builders/{name}/check",
                post(cast_check_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/hostkey",
                post(cast_refresh_hostkey),
            )
            .route("/bff/v1/cast/systems/{system}", put(cast_set_system))
            .route(
                "/bff/v1/cast/secrets",
                get(cast_list_secrets).put(cast_put_secret),
            )
            .route("/bff/v1/cast/secrets/{name}", delete(cast_delete_secret))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        Box::pin(async move {
            let rz = self.backend.fetch_readyz().await;
            let status = if rz.status == "ready" || rz.status == "ok" {
                "ok".to_owned()
            } else {
                rz.status
            };
            ("cast".to_owned(), status)
        })
    }

    fn list_ssh_keys(&self, _id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(async move { self.backend.list_ssh_keys().await }))
    }

    fn add_ssh_key(
        &self,
        _id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            if !halo_core::format::validate_ssh_pubkey(&req.public_key) {
                return Err(BffError::bad_request("invalid OpenSSH public key"));
            }
            self.backend.add_ssh_key(&req).await
        }))
    }

    fn delete_ssh_key(
        &self,
        _id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        Some(Box::pin(async move {
            self.backend.delete_ssh_key(&key_id).await?;
            Ok(ActionResult {
                ok: true,
                message: "SSH key removed".to_owned(),
                redirect: None,
            })
        }))
    }
}

async fn cast_overview(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<CastOverview>> {
    let is_admin = state.host.identity(&headers).is_admin_for("cast");
    let mut ov = state.backend.overview().await?;
    if !is_admin {
        let private_ids: std::collections::BTreeSet<String> = ov
            .repos
            .iter()
            .filter(|r| r.private)
            .map(|r| r.id.clone())
            .collect();
        let private_names: std::collections::BTreeSet<String> = ov
            .repos
            .iter()
            .filter(|r| r.private)
            .map(|r| r.full_name.clone())
            .collect();
        ov.repos.retain(|r| !r.private);
        ov.runs.retain(|run| {
            !private_ids.contains(&run.repo_id) && !private_names.contains(&run.repo)
        });
    }
    Ok(Json(ov))
}

async fn cast_run_detail(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<RunDetail>> {
    let is_admin = state.host.identity(&headers).is_admin_for("cast");
    let mut detail = state.backend.run_detail(&id).await?;
    let ov = state.backend.overview().await.ok();
    if let Some(ov) = ov
        && let Some(repo) = ov
            .repos
            .iter()
            .find(|r| r.id == detail.run.repo_id || r.full_name == detail.run.repo)
    {
        if detail.run.repo.is_empty() || detail.run.repo == detail.run.repo_id {
            detail.run.repo = repo.full_name.clone();
        }
        if repo.private && !is_admin {
            let _ = state.host.require_admin(&headers, "cast")?;
        }
    }
    Ok(Json(detail))
}

async fn cast_trigger_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<TriggerRunReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.trigger_run(&req).await?))
}

async fn cast_cancel_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.cancel_run(&id).await?))
}

async fn cast_restart_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.restart_run(&id).await?))
}

async fn cast_restart_job(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.restart_job(&id).await?))
}

async fn cast_retry_publication(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.retry_publication(&id).await?))
}

async fn cast_job_log(
    State(state): State<Arc<CastRouteState>>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<String> {
    state.backend.job_log(&id).await
}

async fn cast_job_log_stream(
    State(state): State<Arc<CastRouteState>>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Response> {
    Ok(state
        .backend
        .stream_log_sse("job", &id)
        .await?
        .into_response())
}

async fn cast_run_log_stream(
    State(state): State<Arc<CastRouteState>>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Response> {
    Ok(state
        .backend
        .stream_log_sse("run", &id)
        .await?
        .into_response())
}

async fn cast_builders(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<BuildersState>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.builders().await?))
}

async fn cast_save_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<BuilderInput>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.save_builder(&req).await?))
}

async fn cast_delete_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.delete_builder(&name).await?))
}

async fn cast_check_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.check_builder(&name).await?))
}

async fn cast_refresh_hostkey(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.refresh_hostkey(&name).await?))
}

async fn cast_set_system(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(system): Path<String>,
    Json(req): Json<SetSystemReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.set_system(&system, &req).await?))
}

#[derive(Deserialize)]
struct RepoOptQuery {
    #[serde(default)]
    repo: Option<String>,
}

async fn cast_list_secrets(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Query(q): Query<RepoOptQuery>,
) -> BffResult<Json<Vec<SecretStatus>>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.list_secrets(q.repo.as_deref()).await?))
}

async fn cast_put_secret(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PutSecretReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.put_secret(&req).await?))
}

async fn cast_delete_secret(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<RepoOptQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(
        state
            .backend
            .delete_secret(&name, q.repo.as_deref())
            .await?,
    ))
}

pub struct CastBackend {
    http: reqwest::Client,
    base_url: String,
    host_header: Option<String>,
    token: TokenFileLoader,
    cache: BffCache,
}

impl CastBackend {
    pub fn new(
        http: reqwest::Client,
        base_url: String,
        host_header: Option<String>,
        token: TokenFileLoader,
        cache: BffCache,
    ) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            host_header,
            token,
            cache,
        }
    }

    fn extra_headers(&self) -> Vec<(&str, &str)> {
        match &self.host_header {
            Some(h) => vec![("host", h.as_str())],
            None => Vec::new(),
        }
    }

    async fn fetch_readyz(&self) -> ReadyzInfo {
        let url = format!("{}/readyz", self.base_url);
        let mut req = self.http.get(&url).timeout(Duration::from_secs(2));
        if let Some(h) = &self.host_header {
            req = req.header("host", h);
        }
        match req.send().await {
            Ok(res) if res.status().is_success() => {
                if let Ok(val) = res.json::<serde_json::Value>().await {
                    return ReadyzInfo {
                        status: val
                            .get("status")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ready")
                            .to_owned(),
                        service: val
                            .get("service")
                            .and_then(|v| v.as_str())
                            .unwrap_or("cast")
                            .to_owned(),
                        version: val
                            .get("version")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        checks: val
                            .get("checks")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({})),
                    };
                }
                ReadyzInfo {
                    status: "ready".to_owned(),
                    service: "cast".to_owned(),
                    version: String::new(),
                    checks: serde_json::json!({}),
                }
            }
            Ok(res) => ReadyzInfo {
                status: format!("http_{}", res.status().as_u16()),
                service: "cast".to_owned(),
                version: String::new(),
                checks: serde_json::json!({}),
            },
            Err(e) => ReadyzInfo {
                status: "unreachable".to_owned(),
                service: "cast".to_owned(),
                version: String::new(),
                checks: serde_json::json!({ "error": e.to_string() }),
            },
        }
    }

    pub async fn overview(&self) -> BffResult<CastOverview> {
        const KEY: &str = "cast:overview";
        if let Some(ov) = self.cache.get_json::<CastOverview>(KEY).await {
            return Ok(ov);
        }
        let hdrs = self.extra_headers();
        let repos_url = format!("{}/api/v1/repos", self.base_url);
        let runs_url = format!("{}/api/v1/runs", self.base_url);
        let (repos_val, runs_val, readyz) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &repos_url,
                None,
                &hdrs,
            ),
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &runs_url,
                None,
                &hdrs,
            ),
            self.fetch_readyz(),
        );

        let repos: Vec<RepoSummary> = repos_val
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("repos").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(parse_repo_summary)
            .collect();

        let repo_names: BTreeMap<String, String> = repos
            .iter()
            .filter(|r| !r.id.is_empty() && !r.full_name.is_empty())
            .map(|r| (r.id.clone(), r.full_name.clone()))
            .collect();

        let runs = runs_val
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("runs").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|raw| {
                let mut run = parse_run_summary(raw);
                if (run.repo.is_empty() || run.repo == run.repo_id)
                    && let Some(full) = repo_names.get(&run.repo_id)
                {
                    run.repo = full.clone();
                }
                run
            })
            .collect();

        let ov = CastOverview {
            repos,
            runs,
            readyz,
        };
        self.cache.put_json(KEY, &ov).await;
        Ok(ov)
    }

    pub async fn run_detail(&self, run_id: &str) -> BffResult<RunDetail> {
        let hdrs = self.extra_headers();
        let seg = encode_segment(run_id);
        let run_url = format!("{}/api/v1/runs/{seg}", self.base_url);
        let jobs_url = format!("{}/api/v1/runs/{seg}/jobs", self.base_url);
        let (run_res, jobs_res) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &run_url,
                None,
                &hdrs,
            ),
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &jobs_url,
                None,
                &hdrs,
            ),
        );
        let val = run_res?;
        let run = parse_run_summary(val.clone());
        let jobs_arr = jobs_res
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("jobs").and_then(|a| a.as_array()))
                    .cloned()
            })
            .or_else(|| val.get("jobs").and_then(|v| v.as_array()).cloned())
            .unwrap_or_default();
        let jobs = jobs_arr
            .into_iter()
            .map(|j| parse_job_detail(j, &self.base_url))
            .collect();
        let eval_warnings =
            parse_warnings(val.get("eval_warnings").or_else(|| val.get("evalWarnings")));
        Ok(RunDetail {
            run,
            jobs,
            eval_warnings,
        })
    }

    pub async fn trigger_run(&self, req: &TriggerRunReq) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let repo_path = encode_path_segments(&req.repo);
        let url = format!("{}/api/v1/repos/{repo_path}/trigger", self.base_url);
        let body = serde_json::json!({
            "branch": req.branch,
            "commit": req.commit,
        });
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("run triggered for {}", req.repo),
            redirect: None,
        })
    }

    pub async fn cancel_run(&self, run_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/cancel",
            self.base_url,
            encode_segment(run_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("run {run_id} cancelled"),
            redirect: None,
        })
    }

    pub async fn restart_run(&self, run_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/restart",
            self.base_url,
            encode_segment(run_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("run {run_id} restarted"),
            redirect: None,
        })
    }

    pub async fn restart_job(&self, job_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/jobs/{}/restart",
            self.base_url,
            encode_segment(job_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("job {job_id} restarted"),
            redirect: None,
        })
    }

    pub async fn retry_publication(&self, pub_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/publications/{}/retry",
            self.base_url,
            encode_segment(pub_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("publication {pub_id} requeued"),
            redirect: None,
        })
    }

    pub async fn job_log(&self, job_id: &str) -> BffResult<String> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/jobs/{}/log",
            self.base_url,
            encode_segment(job_id)
        );
        send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await
    }

    /// Proxies Cast's base64-encoded SSE log stream and emits decoded UTF-8 `LogStreamEvent` frames.
    pub async fn stream_log_sse(
        &self,
        kind: &str,
        id: &str,
    ) -> BffResult<Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>> + use<>>>
    {
        let path = if kind == "run" {
            format!(
                "{}/api/v1/runs/{}/log/stream",
                self.base_url,
                encode_segment(id)
            )
        } else {
            format!(
                "{}/api/v1/jobs/{}/log/stream",
                self.base_url,
                encode_segment(id)
            )
        };
        let mut req = self.http.get(&path).header("accept", "text/event-stream");
        if let Some(h) = &self.host_header {
            req = req.header("host", h);
        }
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("log stream connect failed: {e}")))?;
        if !resp.status().is_success() {
            let st = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(st, &text));
        }

        let mut byte_stream = resp.bytes_stream();
        let stream = async_stream::stream! {
            let mut buf = String::new();
            let mut event_name = String::new();
            let mut data_lines: Vec<String> = Vec::new();
            while let Some(item) = byte_stream.next().await {
                let Ok(bytes) = item else {
                    let ev = LogStreamEvent::Error { error: "upstream stream closed".to_owned() };
                    yield Ok(SseEvent::default().event("error").data(serde_json::to_string(&ev).unwrap_or_default()));
                    break;
                };
                buf.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(nl) = buf.find('\n') {
                    let line = buf[..nl].trim_end_matches('\r').to_owned();
                    buf.drain(..=nl);
                    if line.is_empty() {
                        if !data_lines.is_empty() || !event_name.is_empty() {
                            let data = data_lines.join("\n");
                            if let Some(decoded) = decode_cast_sse_frame(&event_name, &data) {
                                let json = serde_json::to_string(&decoded).unwrap_or_default();
                                yield Ok(SseEvent::default().event("log").data(json));
                            }
                            event_name.clear();
                            data_lines.clear();
                        }
                    } else if let Some(rest) = line.strip_prefix("event:") {
                        event_name = rest.trim().to_owned();
                    } else if let Some(rest) = line.strip_prefix("data:") {
                        data_lines.push(rest.trim_start().to_owned());
                    }
                }
            }
        };
        Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
    }

    pub async fn builders(&self) -> BffResult<BuildersState> {
        let hdrs = self.extra_headers();
        let builders_url = format!("{}/api/v1/builders", self.base_url);
        let systems_url = format!("{}/api/v1/systems", self.base_url);
        let (builders_res, systems_res) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &builders_url,
                None,
                &hdrs,
            ),
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &systems_url,
                None,
                &hdrs,
            ),
        );
        let builders: Vec<BuilderSummary> = builders_res
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("builders").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(parse_builder)
            .collect();

        let systems: Vec<SystemAssignment> = systems_res
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("systems").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|s| SystemAssignment {
                id: s
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                system: s
                    .get("system")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                builder_name: s
                    .get("builder_name")
                    .or_else(|| s.get("builder"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
            })
            .collect();

        let mut capabilities: BTreeMap<String, BTreeMap<String, CapabilityRecord>> =
            BTreeMap::new();
        for b in &builders {
            let cap_url = format!(
                "{}/api/v1/builders/{}/capabilities",
                self.base_url,
                encode_segment(&b.name)
            );
            if let Ok(val) = send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &cap_url,
                None,
                &hdrs,
            )
            .await
                && let Some(arr) = val
                    .as_array()
                    .or_else(|| val.get("capabilities").and_then(|a| a.as_array()))
            {
                let mut map = BTreeMap::new();
                for c in arr {
                    let sys = c
                        .get("system")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned();
                    if !sys.is_empty() {
                        map.insert(
                            sys.clone(),
                            CapabilityRecord {
                                system: sys,
                                status: c
                                    .get("status")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("unknown")
                                    .to_owned(),
                                ready: c.get("ready").and_then(|v| v.as_bool()).unwrap_or(false),
                                current: c
                                    .get("current")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false),
                                error: c.get("error").and_then(|v| v.as_str()).map(str::to_owned),
                            },
                        );
                    }
                }
                capabilities.insert(b.name.clone(), map);
            }
        }

        Ok(BuildersState {
            builders,
            systems,
            capabilities,
        })
    }

    pub async fn save_builder(&self, req: &BuilderInput) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/builders", self.base_url);
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{}' saved", req.name),
            redirect: None,
        })
    }

    pub async fn delete_builder(&self, name: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/builders/{}", self.base_url, encode_segment(name));
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{name}' deleted"),
            redirect: None,
        })
    }

    pub async fn check_builder(&self, name: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/check",
            self.base_url,
            encode_segment(name)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{name}' check completed"),
            redirect: None,
        })
    }

    pub async fn refresh_hostkey(&self, name: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/hostkey",
            self.base_url,
            encode_segment(name)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{name}' hostkey updated"),
            redirect: None,
        })
    }

    pub async fn set_system(&self, system: &str, req: &SetSystemReq) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/systems/{}",
            self.base_url,
            encode_segment(system)
        );
        let body =
            serde_json::json!({ "builder": req.builder_name, "builder_name": req.builder_name });
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PUT,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("assigned {system} -> {}", req.builder_name),
            redirect: None,
        })
    }

    pub async fn list_secrets(&self, repo: Option<&str>) -> BffResult<Vec<SecretStatus>> {
        let hdrs = self.extra_headers();
        let url = match repo.filter(|r| !r.is_empty()) {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets",
                self.base_url,
                encode_path_segments(r)
            ),
            None => format!("{}/api/v1/secrets", self.base_url),
        };
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs)
                .await
                .unwrap_or_else(|_| serde_json::json!([]));
        let arr = val
            .as_array()
            .or_else(|| val.get("secrets").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .map(|s| SecretStatus {
                name: s
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                scope: repo.unwrap_or("global").to_owned(),
                updated_at: opt_ts_field(&s, "updated_at", "updatedAt"),
                saved: true,
            })
            .collect())
    }

    pub async fn put_secret(&self, req: &PutSecretReq) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = match req.repo.as_deref().filter(|r| !r.is_empty()) {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets/{}",
                self.base_url,
                encode_path_segments(r),
                encode_segment(&req.name)
            ),
            None => format!(
                "{}/api/v1/secrets/{}",
                self.base_url,
                encode_segment(&req.name)
            ),
        };
        let body = serde_json::json!({ "value": req.value });
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PUT,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("secret '{}' saved", req.name),
            redirect: None,
        })
    }

    pub async fn delete_secret(&self, name: &str, repo: Option<&str>) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = match repo.filter(|r| !r.is_empty()) {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets/{}",
                self.base_url,
                encode_path_segments(r),
                encode_segment(name)
            ),
            None => format!("{}/api/v1/secrets/{}", self.base_url, encode_segment(name)),
        };
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("secret '{name}' deleted"),
            redirect: None,
        })
    }

    pub async fn list_ssh_keys(&self) -> BffResult<Vec<SshKeyItem>> {
        let hdrs = self.extra_headers();
        proxy_list_ssh_keys(&self.http, &self.token, &self.base_url, &hdrs).await
    }

    pub async fn add_ssh_key(&self, req: &CreateSshKeyReq) -> BffResult<SshKeyItem> {
        let hdrs = self.extra_headers();
        proxy_add_ssh_key(&self.http, &self.token, &self.base_url, req, &hdrs).await
    }

    pub async fn delete_ssh_key(&self, id: &str) -> BffResult<()> {
        let hdrs = self.extra_headers();
        proxy_delete_ssh_key(&self.http, &self.token, &self.base_url, id, &hdrs).await
    }
}

/// Decodes a Cast SSE log frame (base64-encoded `data` chunks) into a clean `LogStreamEvent`.
pub fn decode_cast_sse_frame(event_name: &str, data: &str) -> Option<LogStreamEvent> {
    match event_name {
        "reset" => {
            let v: serde_json::Value = serde_json::from_str(data).unwrap_or_default();
            Some(LogStreamEvent::Reset {
                offset: v.get("offset").and_then(|n| n.as_u64()).unwrap_or(0) as usize,
                truncated: v
                    .get("truncated")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false),
            })
        }
        "data" | "" => {
            let decoded = STANDARD
                .decode(data.trim())
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_else(|_| data.to_owned());
            Some(LogStreamEvent::Data { chunk: decoded })
        }
        "done" => Some(LogStreamEvent::Done),
        "error" => {
            let v: serde_json::Value = serde_json::from_str(data).unwrap_or_default();
            let error = v
                .get("error")
                .and_then(|s| s.as_str())
                .unwrap_or(data)
                .to_owned();
            Some(LogStreamEvent::Error { error })
        }
        _ => None,
    }
}

fn str_field(v: &serde_json::Value, a: &str, b: &str) -> String {
    v.get(a)
        .or_else(|| v.get(b))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_owned()
}

fn opt_str_field(v: &serde_json::Value, a: &str, b: &str) -> Option<String> {
    v.get(a)
        .or_else(|| v.get(b))
        .and_then(|x| x.as_str())
        .map(str::to_owned)
}

fn opt_ts_field(v: &serde_json::Value, a: &str, b: &str) -> Option<String> {
    let raw = v.get(a).or_else(|| v.get(b))?;
    if let Some(n) = raw.as_i64() {
        let iso = halo_core::format::epoch_to_iso(n);
        return (!iso.is_empty()).then_some(iso);
    }
    if let Some(f) = raw.as_f64()
        && f.is_finite()
        && f > 0.0
    {
        let iso = halo_core::format::epoch_to_iso(f as i64);
        return (!iso.is_empty()).then_some(iso);
    }
    let s = raw.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|c| c.is_ascii_digit())
        && let Ok(n) = s.parse::<i64>()
    {
        let iso = halo_core::format::epoch_to_iso(n);
        return (!iso.is_empty()).then_some(iso);
    }
    Some(s.to_owned())
}

fn ts_field(v: &serde_json::Value, a: &str, b: &str) -> String {
    opt_ts_field(v, a, b).unwrap_or_default()
}

fn parse_repo_summary(v: serde_json::Value) -> RepoSummary {
    let owner = str_field(&v, "owner", "namespace");
    let name = str_field(&v, "name", "repo");
    let full = opt_str_field(&v, "full_name", "fullName")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if owner.is_empty() {
                name.clone()
            } else {
                format!("{owner}/{name}")
            }
        });
    RepoSummary {
        id: str_field(&v, "id", "id"),
        forge: str_field(&v, "forge", "forge"),
        owner,
        name,
        full_name: full,
        url: str_field(&v, "url", "clone_url"),
        default_branch: str_field(&v, "default_branch", "defaultBranch"),
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true),
        private: v.get("private").and_then(|b| b.as_bool()).unwrap_or(false),
        poll_interval: v.get("poll_interval").and_then(|n| n.as_u64()).unwrap_or(0),
        created_at: ts_field(&v, "created_at", "createdAt"),
    }
}

fn parse_run_summary(v: serde_json::Value) -> RunSummary {
    let trigger = v.get("trigger").map(|t| RunTrigger {
        kind: t
            .get("kind")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        manual: t.get("manual").and_then(|x| x.as_bool()).unwrap_or(false),
        tag: t.get("tag").and_then(|x| x.as_str()).map(str::to_owned),
        source: t.get("source").and_then(|x| x.as_str()).map(str::to_owned),
    });
    let base_branch = str_field(&v, "branch", "ref");
    let branch = match trigger.as_ref().and_then(|t| t.tag.as_deref()) {
        Some(tag) if !tag.is_empty() && !base_branch.contains(tag) => {
            format!("{base_branch} · tag {tag}")
        }
        _ => base_branch,
    };
    RunSummary {
        id: str_field(&v, "id", "id"),
        number: v.get("number").and_then(|n| n.as_i64()),
        repo_id: str_field(&v, "repo_id", "repoId"),
        repo: str_field(&v, "repo", "repo_name"),
        branch,
        commit: str_field(&v, "commit", "commit_sha"),
        pr_number: v
            .get("pr_number")
            .or_else(|| v.get("prNumber"))
            .and_then(|n| n.as_i64()),
        status: str_field(&v, "status", "state"),
        priority: v.get("priority").and_then(|n| n.as_i64()).unwrap_or(0) as i32,
        created_at: ts_field(&v, "created_at", "createdAt"),
        started_at: opt_ts_field(&v, "started_at", "startedAt"),
        finished_at: opt_ts_field(&v, "finished_at", "finishedAt"),
        eval_log_id: opt_str_field(&v, "eval_log_id", "evalLogId"),
        error: opt_str_field(&v, "error", "error"),
        trigger,
    }
}

fn parse_warnings(v: Option<&serde_json::Value>) -> Vec<EvalWarning> {
    v.and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|w| EvalWarning {
                    level: w
                        .get("level")
                        .and_then(|s| s.as_str())
                        .unwrap_or("warn")
                        .to_owned(),
                    message: w
                        .get("message")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    count: w.get("count").and_then(|n| n.as_u64()).unwrap_or(1) as u32,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_job_detail(v: serde_json::Value, _base_url: &str) -> JobDetail {
    let id = str_field(&v, "id", "id");
    let publications: Vec<JobPublication> = v
        .get("publications")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|p| JobPublication {
                    id: str_field(p, "id", "id"),
                    target_cache: str_field(p, "target_cache", "targetCache"),
                    pin_name: opt_str_field(p, "pin_name", "pinName"),
                    status: str_field(p, "status", "status"),
                    attempts: p.get("attempts").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
                    last_error: opt_str_field(p, "last_error", "lastError"),
                    next_attempt_at: opt_ts_field(p, "next_attempt_at", "nextAttemptAt"),
                })
                .collect()
        })
        .unwrap_or_default();
    let artifacts = v
        .get("artifacts")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|a| {
                    let name = str_field(a, "name", "name");
                    ArtifactItem {
                        download_url: format!(
                            "/bff/v1/cast/jobs/{}/artifacts/{}",
                            encode_segment(&id),
                            encode_segment(&name)
                        ),
                        name,
                        size_bytes: a
                            .get("size_bytes")
                            .or_else(|| a.get("size"))
                            .and_then(|n| n.as_u64())
                            .unwrap_or(0),
                        content_type: opt_str_field(a, "content_type", "contentType"),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let raw_status = str_field(&v, "status", "state");
    let cached = raw_status == "cached"
        || v.get("cached").and_then(|b| b.as_bool()).unwrap_or(false)
        || v.get("cache_status").and_then(|s| s.as_str()) == Some("cached");
    let status = if raw_status == "cached" {
        "succeeded".to_owned()
    } else {
        raw_status
    };
    let pin = opt_str_field(&v, "pin", "pin")
        .or_else(|| publications.iter().find_map(|p| p.pin_name.clone()));
    JobDetail {
        id,
        run_id: str_field(&v, "run_id", "runId"),
        attr: str_field(&v, "attr", "attribute"),
        source_attr: opt_str_field(&v, "source_attr", "sourceAttr"),
        recipe: opt_str_field(&v, "recipe", "recipe"),
        system: str_field(&v, "system", "system"),
        status,
        cached,
        builder: opt_str_field(&v, "builder", "builder"),
        drv_path: opt_str_field(&v, "drv_path", "drvPath"),
        outputs: v
            .get("outputs")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        publications,
        artifacts,
        pin,
        started_at: opt_ts_field(&v, "started_at", "startedAt"),
        finished_at: opt_ts_field(&v, "finished_at", "finishedAt"),
        attempts: v.get("attempts").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        log_id: opt_str_field(&v, "log_id", "logId"),
        error: opt_str_field(&v, "error", "error"),
        warnings: parse_warnings(v.get("warnings")),
    }
}

fn parse_builder(v: serde_json::Value) -> BuilderSummary {
    BuilderSummary {
        id: str_field(&v, "id", "id"),
        name: str_field(&v, "name", "name"),
        address: str_field(&v, "address", "host"),
        user: str_field(&v, "user", "user"),
        jobs: v
            .get("jobs")
            .or_else(|| v.get("max_jobs"))
            .and_then(|n| n.as_u64())
            .unwrap_or(1) as u32,
        speed: v
            .get("speed")
            .or_else(|| v.get("speed_factor"))
            .and_then(|n| n.as_u64())
            .unwrap_or(1) as u32,
        features: v
            .get("features")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        systems: v
            .get("systems")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true),
        host_key: str_field(&v, "host_key", "hostKey"),
        last_check: opt_ts_field(&v, "last_check", "lastCheck"),
        last_error: opt_str_field(&v, "last_error", "lastError"),
    }
}

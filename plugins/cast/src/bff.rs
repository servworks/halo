//! Cast BFF plugin: pooled HTTP client, SSE log proxy, artifact proxy, rules, queues, builders & secrets.

use crate::protocol::{
    AddRepoReq, ArtifactItem, AttemptObservation, BuilderCacheStats, BuilderInput,
    BuilderInspectResult, BuilderInventory, BuilderPolicy, BuilderProfile, BuilderSummary,
    BuildersState, CapabilityRecord, CastMetrics, CastOverview, CheckResultEntry,
    DAEMON_SECRET_FIELDS, DEFAULT_SYSTEMS, DaemonSecretStatus, DispatchRunReq, EvalWarning,
    FeedEvent, HostkeyCandidateResult, JobAttempt, JobDetail, JobPublication, LogStreamEvent,
    ManifestJobEntry, PinClaim, ProbeBuilderReq, PutDaemonSecretsReq, PutSecretReq, QueueRunEntry,
    QueuesState, RepoRulesCache, RepoRulesConfig, RepoRulesTrigger, RepoSettingsPayload,
    RepoSummary, ReusedFrom, RunDetail, RunManifest, RunSummary, RunTrigger, SecretStatus,
    SetRepoCachesReq, SetRunPriorityReq, SetSystemReq, SystemAssignment, ToggleRepoReq,
    TransferPinReq, TriggerRefReq, TriggerRunReq, is_active_status, is_valid_address,
    is_valid_branch, is_valid_builder_name, is_valid_features, is_valid_git_url, is_valid_host_key,
    is_valid_identifier, is_valid_secret_name, is_valid_system, normalize_status,
    parse_repo_owner_name_from_url,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{
        IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::{delete, get, patch, post, put},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{StreamExt, stream};
use halo_core::format::{validate_cache_name, validate_segment};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    env_cred_or_path, env_path, env_str, proxy_add_ssh_key, proxy_delete_ssh_key,
    proxy_list_ssh_keys, send_json_with_token, send_text_with_token, unix_now,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, ReadyzInfo, SshKeyItem,
    routes::encode_segment,
};
use reqwest::Method;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct CastPluginConfig {
    pub url: String,
    pub metrics_url: String,
    pub host: Option<String>,
    pub token_file: Option<PathBuf>,
    pub secrets_dir: Option<PathBuf>,
    pub default_systems: Vec<String>,
    pub cache_ttl_secs: u64,
}

impl Default for CastPluginConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8085".to_owned(),
            metrics_url: "http://127.0.0.1:8090/metrics".to_owned(),
            host: None,
            token_file: None,
            secrets_dir: None,
            default_systems: DEFAULT_SYSTEMS.iter().map(|s| (*s).to_owned()).collect(),
            cache_ttl_secs: 15,
        }
    }
}

impl CastPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = env_str("CAST_URL") {
            cfg.url = v;
        }
        if let Some(v) = env_str("CAST_METRICS_URL") {
            cfg.metrics_url = v;
        }
        cfg.host = env_str("CAST_HOST");
        cfg.token_file = env_cred_or_path("CAST_TOKEN_FILE", "cast-token");
        cfg.secrets_dir = env_path("CAST_SECRETS_DIR").or_else(|| env_path("CI_SECRETS"));
        if let Some(v) = env_str("CI_SYSTEMS") {
            let parsed: Vec<String> = v.split_whitespace().map(str::to_owned).collect();
            if !parsed.is_empty() {
                cfg.default_systems = parsed;
            }
        }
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
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let ssh_http = reqwest::Client::builder()
            .pool_max_idle_per_host(8)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let stream_http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .connect_timeout(Duration::from_secs(10))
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
        )
        .with_clients(ssh_http, stream_http)
        .with_metrics_url(cfg.metrics_url)
        .with_secrets_dir(cfg.secrets_dir)
        .with_default_systems(cfg.default_systems);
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
            .route("/bff/v1/cast/queues", get(cast_queues))
            .route("/bff/v1/cast/feed/stream", get(cast_feed_stream))
            .route("/bff/v1/cast/metrics", get(cast_metrics))
            .route("/bff/v1/cast/repos", post(cast_add_repo))
            .route(
                "/bff/v1/cast/repos/{owner}/{name}",
                patch(cast_toggle_repo).delete(cast_remove_repo),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/runs",
                get(cast_repo_runs),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/dispatch",
                post(cast_dispatch_run),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/triggers",
                post(cast_trigger_ref),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/rules",
                get(cast_get_repo_rules).put(cast_save_repo_rules),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/caches",
                get(cast_get_repo_caches)
                    .put(cast_set_repo_caches)
                    .delete(cast_clear_repo_caches),
            )
            .route("/bff/v1/cast/badge/{owner}/{name}", get(cast_repo_badge))
            .route("/bff/v1/cast/runs/trigger", post(cast_trigger_run))
            .route("/bff/v1/cast/runs/cancel-all", post(cast_cancel_all_runs))
            .route("/bff/v1/cast/runs/{id}", get(cast_run_detail))
            .route("/bff/v1/cast/runs/{id}/manifests", get(cast_run_manifests))
            .route("/bff/v1/cast/runs/{id}/cancel", post(cast_cancel_run))
            .route("/bff/v1/cast/runs/{id}/restart", post(cast_restart_run))
            .route(
                "/bff/v1/cast/runs/{id}/priority",
                post(cast_set_run_priority),
            )
            .route("/bff/v1/cast/runs/{id}/log", get(cast_run_log))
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
            .route("/bff/v1/cast/jobs/{id}/artifacts", get(cast_job_artifacts))
            .route(
                "/bff/v1/cast/jobs/{id}/artifacts/{name}",
                get(cast_job_artifact),
            )
            .route("/bff/v1/cast/jobs/{id}/nar", get(cast_job_nar))
            .route("/bff/v1/cast/jobs/{id}/attempts", get(cast_job_attempts))
            .route(
                "/bff/v1/cast/attempts/{id}/observations",
                get(cast_attempt_observations),
            )
            .route(
                "/bff/v1/cast/publications/{id}/retry",
                post(cast_retry_publication),
            )
            .route(
                "/bff/v1/cast/builders",
                get(cast_builders).post(cast_save_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}",
                put(cast_update_builder).delete(cast_delete_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/check",
                post(cast_check_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/hostkey",
                post(cast_refresh_hostkey),
            )
            .route(
                "/bff/v1/cast/builders/{name}/inspect",
                post(cast_inspect_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/policy",
                get(cast_get_builder_policy).put(cast_put_builder_policy),
            )
            .route(
                "/bff/v1/cast/builders/{name}/job-probe",
                post(cast_job_probe_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/probe",
                post(cast_probe_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/probe/{system}/cancel",
                post(cast_cancel_probe),
            )
            .route("/bff/v1/cast/systems/{system}", put(cast_set_system))
            .route(
                "/bff/v1/cast/systems/{system}/verify",
                post(cast_verify_system),
            )
            .route("/bff/v1/cast/systems/{system}/test", post(cast_test_system))
            .route("/bff/v1/cast/pins", get(cast_list_pins))
            .route("/bff/v1/cast/pins/{key}", delete(cast_delete_pin))
            .route("/bff/v1/cast/pins/{key}/transfer", post(cast_transfer_pin))
            .route(
                "/bff/v1/cast/daemon-secrets",
                get(cast_list_daemon_secrets).put(cast_save_daemon_secrets),
            )
            .route(
                "/bff/v1/cast/daemon-secrets/{name}",
                delete(cast_delete_daemon_secret),
            )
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
            let status = if rz.status == "ready" || rz.status == "ok" || rz.status == "active" {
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

fn filter_visible_overview(ov: &mut CastOverview, signed_in: bool) {
    if signed_in {
        return;
    }
    let visible_ids: BTreeSet<String> = ov
        .repos
        .iter()
        .filter(|r| !r.private)
        .map(|r| r.id.clone())
        .collect();
    let visible_names: BTreeSet<String> = ov
        .repos
        .iter()
        .filter(|r| !r.private)
        .map(|r| r.full_name.clone())
        .collect();
    let has_repos = !ov.repos.is_empty();
    ov.repos.retain(|r| !r.private);
    if has_repos {
        ov.runs.retain(|run| {
            visible_names.contains(&run.repo)
                || (!run.repo_id.is_empty() && visible_ids.contains(&run.repo_id))
        });
    }
}

async fn ensure_run_visible(
    state: &CastRouteState,
    headers: &HeaderMap,
    detail: &RunDetail,
) -> BffResult<()> {
    if state.host.identity(headers).signed_in() {
        return Ok(());
    }
    let ov = state.backend.overview().await?;
    let repo = ov.repos.iter().find(|r| {
        r.full_name == detail.run.repo
            || (!detail.run.repo_id.is_empty() && r.id == detail.run.repo_id)
    });
    match repo {
        Some(r) if !r.private => Ok(()),
        _ => Err(BffError::forbidden(
            "sign in to view this private repository",
        )),
    }
}

async fn ensure_job_visible(
    state: &CastRouteState,
    headers: &HeaderMap,
    job_id: &str,
) -> BffResult<()> {
    if state.host.identity(headers).signed_in() {
        return Ok(());
    }
    let mut ov = state.backend.overview().await?;
    filter_visible_overview(&mut ov, false);
    for run in &ov.runs {
        if let Ok(detail) = state.backend.run_detail(&run.id).await
            && detail.jobs.iter().any(|j| j.id == job_id)
        {
            return Ok(());
        }
    }
    Err(BffError::forbidden(
        "sign in to view this private repository",
    ))
}

async fn ensure_repo_visible(
    state: &CastRouteState,
    headers: &HeaderMap,
    full_name: &str,
) -> BffResult<()> {
    if state.host.identity(headers).signed_in() {
        return Ok(());
    }
    let ov = state.backend.overview().await?;
    match ov.repos.iter().find(|r| r.full_name == full_name) {
        Some(r) if !r.private => Ok(()),
        _ => Err(BffError::forbidden(
            "sign in to view this private repository",
        )),
    }
}

fn encoded_repo(full: &str) -> BffResult<String> {
    crate::protocol::repo_path(full).ok_or_else(|| BffError::bad_request("invalid repository path"))
}

fn validate_repo_parts(owner: &str, name: &str) -> BffResult<String> {
    if owner.len() > 200 || !owner.split('/').all(validate_segment) || !validate_segment(name) {
        return Err(BffError::bad_request("invalid repository owner or name"));
    }
    Ok(format!("{owner}/{name}"))
}

#[derive(Deserialize)]
struct BranchOptQuery {
    #[serde(default)]
    branch: Option<String>,
}

#[derive(Deserialize)]
struct NarFormatQuery {
    #[serde(default)]
    format: Option<String>,
}

async fn cast_feed_stream(State(state): State<Arc<CastRouteState>>) -> BffResult<Response> {
    Ok(state.backend.stream_feed_sse().await.into_response())
}

async fn cast_metrics(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<CastMetrics>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    Ok(Json(state.backend.metrics().await))
}

async fn cast_repo_runs(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Query(q): Query<BranchOptQuery>,
) -> BffResult<Json<Vec<RunSummary>>> {
    let full = validate_repo_parts(&owner, &name)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    let branch = q.branch.as_deref().map(str::trim).filter(|b| !b.is_empty());
    if let Some(b) = branch
        && !is_valid_branch(b)
    {
        return Err(BffError::bad_request("invalid branch name"));
    }
    Ok(Json(state.backend.repo_runs(&full, branch).await?))
}

async fn cast_dispatch_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Json(req): Json<DispatchRunReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.dispatch_run(&full, &req).await?))
}

async fn cast_trigger_ref(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Json(req): Json<TriggerRefReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.trigger_ref(&full, &req).await?))
}

async fn cast_repo_badge(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Query(q): Query<BranchOptQuery>,
) -> BffResult<Response> {
    let clean_name = name.strip_suffix(".svg").unwrap_or(&name);
    let full = validate_repo_parts(&owner, clean_name)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    let branch = q.branch.as_deref().map(str::trim).filter(|b| !b.is_empty());
    state.backend.proxy_badge(&owner, clean_name, branch).await
}

async fn cast_overview(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<CastOverview>> {
    let signed_in = state.host.identity(&headers).signed_in();
    let mut ov = state.backend.overview().await?;
    let global_limit_reached = ov.runs.len() == 100;
    filter_visible_overview(&mut ov, signed_in);
    if global_limit_reached {
        state.backend.fill_missing_latest(&mut ov).await;
    }
    Ok(Json(ov))
}

async fn cast_queues(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<QueuesState>> {
    let signed_in = state.host.identity(&headers).signed_in();
    let mut ov = state.backend.overview().await?;
    filter_visible_overview(&mut ov, signed_in);

    let repo_by_name: BTreeMap<String, RepoSummary> = ov
        .repos
        .iter()
        .map(|r| (r.full_name.clone(), r.clone()))
        .collect();
    let repo_by_id: BTreeMap<String, RepoSummary> = ov
        .repos
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.clone(), r.clone()))
        .collect();

    let mut active: Vec<RunSummary> = ov
        .runs
        .into_iter()
        .filter(|r| is_active_status(&r.status))
        .collect();
    active.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });

    let requests = active.into_iter().filter_map(|run| {
        let repo = repo_by_name
            .get(&run.repo)
            .or_else(|| repo_by_id.get(&run.repo_id))?
            .clone();
        let backend = &state.backend;
        Some(async move {
            let mut detail = backend
                .run_with_jobs(&run.id)
                .await
                .unwrap_or_else(|_| RunDetail {
                    run,
                    ..Default::default()
                });
            detail.run.repo = repo.full_name.clone();
            QueueRunEntry { repo, detail }
        })
    });
    let entries = stream::iter(requests).buffered(4).collect().await;

    Ok(Json(QueuesState {
        active_runs: entries,
    }))
}

async fn cast_add_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.add_repo(&req).await?))
}

async fn cast_toggle_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Json(req): Json<ToggleRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(
        state.backend.set_repo_enabled(&full, req.enabled).await?,
    ))
}

async fn cast_remove_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.remove_repo(&full).await?))
}

async fn cast_get_repo_rules(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
) -> BffResult<Json<RepoSettingsPayload>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.get_repo_rules(&full).await?))
}

async fn cast_save_repo_rules(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Json(req): Json<RepoRulesConfig>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.save_repo_rules(&full, &req).await?))
}

async fn cast_get_repo_caches(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
) -> BffResult<Json<Vec<String>>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.get_repo_caches(&full).await?))
}

async fn cast_set_repo_caches(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Json(req): Json<SetRepoCachesReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(
        state.backend.set_repo_caches(&full, &req.caches).await?,
    ))
}

async fn cast_clear_repo_caches(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.clear_repo_caches(&full).await?))
}

async fn cast_run_detail(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<RunDetail>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    let signed_in = state.host.identity(&headers).signed_in();
    let mut detail = state.backend.run_detail(&id).await?;
    if let Ok(ov) = state.backend.overview().await
        && let Some(repo) = ov.repos.iter().find(|r| {
            r.id == detail.run.repo_id
                || (!detail.run.repo.is_empty() && r.full_name == detail.run.repo)
        })
    {
        if detail.run.repo.is_empty() || detail.run.repo == detail.run.repo_id {
            detail.run.repo = repo.full_name.clone();
        }
        if repo.private && !signed_in {
            return Err(BffError::forbidden(
                "sign in to view this private repository",
            ));
        }
    }
    Ok(Json(detail))
}

async fn cast_trigger_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<TriggerRunReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.trigger_run(&req).await?))
}

async fn cast_cancel_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    Ok(Json(state.backend.cancel_run(&id).await?))
}

async fn cast_cancel_all_runs(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.cancel_all_runs().await?))
}

async fn cast_restart_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    Ok(Json(state.backend.restart_run(&id).await?))
}

async fn cast_set_run_priority(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<SetRunPriorityReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    Ok(Json(
        state.backend.set_run_priority(&id, req.priority).await?,
    ))
}

async fn cast_restart_job(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    Ok(Json(state.backend.restart_job(&id).await?))
}

async fn cast_retry_publication(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid publication identifier"));
    }
    Ok(Json(state.backend.retry_publication(&id).await?))
}

async fn cast_run_log(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<String> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    let detail = state.backend.run_detail(&id).await?;
    ensure_run_visible(&state, &headers, &detail).await?;
    state.backend.run_log(&id).await
}

async fn cast_job_log(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<String> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    ensure_job_visible(&state, &headers, &id).await?;
    state.backend.job_log(&id).await
}

async fn cast_job_log_stream(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Response> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    ensure_job_visible(&state, &headers, &id).await?;
    Ok(state
        .backend
        .stream_log_sse("job", &id)
        .await?
        .into_response())
}

async fn cast_run_log_stream(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Response> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    let detail = state.backend.run_detail(&id).await?;
    ensure_run_visible(&state, &headers, &detail).await?;
    Ok(state
        .backend
        .stream_log_sse("run", &id)
        .await?
        .into_response())
}

async fn cast_run_manifests(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<Vec<RunManifest>>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    let detail = state.backend.run_detail(&id).await?;
    ensure_run_visible(&state, &headers, &detail).await?;
    Ok(Json(state.backend.run_manifests(&id).await?))
}

async fn cast_job_artifacts(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<Vec<ArtifactItem>>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    ensure_job_visible(&state, &headers, &id).await?;
    Ok(Json(state.backend.job_artifacts(&id).await?))
}

async fn cast_job_artifact(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
) -> BffResult<Response> {
    if !is_valid_identifier(&id) || !is_safe_artifact_name(&name) {
        return Err(BffError::bad_request("invalid job or artifact identifier"));
    }
    ensure_job_visible(&state, &headers, &id).await?;
    state.backend.download_artifact(&id, &name).await
}

async fn cast_job_nar(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<NarFormatQuery>,
) -> BffResult<Response> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    let fmt = match q.format.as_deref().unwrap_or("nar") {
        "tar" => "tar",
        "nar" => "nar",
        _ => return Err(BffError::bad_request("format must be tar or nar")),
    };
    ensure_job_visible(&state, &headers, &id).await?;
    state.backend.download_job_nar(&id, fmt).await
}

async fn cast_job_attempts(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<Vec<JobAttempt>>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    ensure_job_visible(&state, &headers, &id).await?;
    Ok(Json(state.backend.job_attempts(&id).await?))
}

async fn cast_attempt_observations(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<Vec<AttemptObservation>>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid attempt identifier"));
    }
    if !state.host.identity(&headers).signed_in() {
        // Verify attempt belongs to a public job if caller is anonymous.
        let mut ov = state.backend.overview().await?;
        filter_visible_overview(&mut ov, false);
        let mut allowed = false;
        'outer: for run in ov.runs.iter().take(25) {
            if let Ok(detail) = state.backend.run_detail(&run.id).await {
                for job in &detail.jobs {
                    if let Ok(attempts) = state.backend.job_attempts(&job.id).await
                        && attempts.iter().any(|a| a.id == id)
                    {
                        allowed = true;
                        break 'outer;
                    }
                }
            }
        }
        if !allowed {
            return Err(BffError::forbidden(
                "sign in to view observations for this attempt",
            ));
        }
    }
    Ok(Json(state.backend.attempt_observations(&id).await?))
}

async fn cast_builders(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<BuildersState>> {
    let _ = state.host.require_admin(&headers, "cast")?;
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

async fn cast_update_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(mut req): Json<BuilderInput>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    req.name = name;
    Ok(Json(state.backend.save_builder(&req).await?))
}

async fn cast_delete_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.delete_builder(&name).await?))
}

async fn cast_check_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.check_builder(&name).await?))
}

async fn cast_refresh_hostkey(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<HostkeyCandidateResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.refresh_hostkey(&name).await?))
}

async fn cast_inspect_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<BuilderInspectResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.inspect_builder(&name).await?))
}

async fn cast_get_builder_policy(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<BuilderPolicy>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.get_builder_policy(&name).await?))
}

async fn cast_put_builder_policy(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<BuilderPolicy>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.put_builder_policy(&name, &req).await?))
}

async fn cast_job_probe_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.job_probe_builder(&name).await?))
}

async fn cast_probe_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<ProbeBuilderReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) || !is_valid_system(&req.system) {
        return Err(BffError::bad_request("invalid builder or system"));
    }
    Ok(Json(
        state
            .backend
            .probe_builder(&name, &req.system, req.emulated_on.as_deref())
            .await?,
    ))
}

async fn cast_cancel_probe(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((name, system)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) || !is_valid_system(&system) {
        return Err(BffError::bad_request("invalid builder or system"));
    }
    Ok(Json(state.backend.cancel_probe(&name, &system).await?))
}

async fn cast_list_pins(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<PinClaim>>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    Ok(Json(state.backend.list_pins().await?))
}

async fn cast_delete_pin(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&key) {
        return Err(BffError::bad_request("invalid pin key"));
    }
    Ok(Json(state.backend.delete_pin(&key).await?))
}

async fn cast_transfer_pin(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Json(req): Json<TransferPinReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&key) {
        return Err(BffError::bad_request("invalid pin key"));
    }
    let Some((owner, name)) = req.repo.trim().rsplit_once('/') else {
        return Err(BffError::bad_request("target repo must be owner/name"));
    };
    let full = validate_repo_parts(owner, name)?;
    Ok(Json(state.backend.transfer_pin(&key, &full).await?))
}

async fn cast_set_system(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(system): Path<String>,
    Json(req): Json<SetSystemReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_system(&system) {
        return Err(BffError::bad_request("systems look like x86_64-linux"));
    }
    if !req.builder_name.is_empty() && !is_valid_builder_name(&req.builder_name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.set_system(&system, &req).await?))
}

async fn cast_verify_system(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(system): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_system(&system) {
        return Err(BffError::bad_request("systems look like x86_64-linux"));
    }
    Ok(Json(state.backend.verify_system(&system, false).await?))
}

async fn cast_test_system(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(system): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_system(&system) {
        return Err(BffError::bad_request("systems look like x86_64-linux"));
    }
    Ok(Json(state.backend.verify_system(&system, true).await?))
}

async fn cast_list_daemon_secrets(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<DaemonSecretStatus>>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    Ok(Json(state.backend.list_daemon_secrets()))
}

async fn cast_save_daemon_secrets(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PutDaemonSecretsReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.save_daemon_secrets(&req.values)?))
}

async fn cast_delete_daemon_secret(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.delete_daemon_secret(&name)?))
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
    let _ = state.host.require_admin(&headers, "cast")?;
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

fn is_safe_artifact_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('\0')
}

fn now_hms() -> String {
    let secs = unix_now().rem_euclid(86_400);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn tail_lines(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() > max_lines {
        lines[lines.len() - max_lines..].join("\n")
    } else {
        text.to_owned()
    }
}

pub struct CastBackend {
    http: reqwest::Client,
    ssh_http: reqwest::Client,
    stream_http: reqwest::Client,
    base_url: String,
    metrics_url: String,
    host_header: Option<String>,
    token: TokenFileLoader,
    cache: BffCache,
    secrets_dir: Option<PathBuf>,
    default_systems: Vec<String>,
    check_results: RwLock<BTreeMap<String, CheckResultEntry>>,
}

impl CastBackend {
    pub fn new(
        http: reqwest::Client,
        base_url: String,
        host_header: Option<String>,
        token: TokenFileLoader,
        cache: BffCache,
    ) -> Self {
        let ssh_http = reqwest::Client::builder()
            .pool_max_idle_per_host(8)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| http.clone());
        let stream_http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| http.clone());
        Self {
            http,
            ssh_http,
            stream_http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            metrics_url: "http://127.0.0.1:8090/metrics".to_owned(),
            host_header,
            token,
            cache,
            secrets_dir: None,
            default_systems: DEFAULT_SYSTEMS.iter().map(|s| (*s).to_owned()).collect(),
            check_results: RwLock::new(BTreeMap::new()),
        }
    }

    pub fn with_clients(mut self, ssh_http: reqwest::Client, stream_http: reqwest::Client) -> Self {
        self.ssh_http = ssh_http;
        self.stream_http = stream_http;
        self
    }

    pub fn with_metrics_url(mut self, url: String) -> Self {
        if !url.trim().is_empty() {
            self.metrics_url = url.trim().to_owned();
        }
        self
    }

    pub fn with_secrets_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.secrets_dir = dir;
        self
    }

    pub fn with_default_systems(mut self, systems: Vec<String>) -> Self {
        if !systems.is_empty() {
            self.default_systems = systems;
        }
        self
    }

    fn extra_headers(&self) -> Vec<(&str, &str)> {
        match &self.host_header {
            Some(h) => vec![("host", h.as_str())],
            None => Vec::new(),
        }
    }

    fn record_check(&self, key: impl Into<String>, text: impl Into<String>) {
        if let Ok(mut guard) = self.check_results.write() {
            guard.insert(
                key.into(),
                CheckResultEntry {
                    text: text.into(),
                    at: now_hms(),
                },
            );
        }
    }

    fn snapshot_checks(&self) -> BTreeMap<String, CheckResultEntry> {
        self.check_results
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    async fn fetch_readyz(&self) -> ReadyzInfo {
        for endpoint in ["/readyz", "/health"] {
            let url = format!("{}{endpoint}", self.base_url);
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
                    return ReadyzInfo {
                        status: "ready".to_owned(),
                        service: "cast".to_owned(),
                        version: String::new(),
                        checks: serde_json::json!({}),
                    };
                }
                Ok(res) if res.status() == StatusCode::NOT_FOUND && endpoint == "/readyz" => {
                    continue;
                }
                Ok(res) => {
                    return ReadyzInfo {
                        status: format!("http_{}", res.status().as_u16()),
                        service: "cast".to_owned(),
                        version: String::new(),
                        checks: serde_json::json!({}),
                    };
                }
                Err(e) => {
                    return ReadyzInfo {
                        status: "unreachable".to_owned(),
                        service: "cast".to_owned(),
                        version: String::new(),
                        checks: serde_json::json!({ "error": e.to_string() }),
                    };
                }
            }
        }
        ReadyzInfo {
            status: "unreachable".to_owned(),
            service: "cast".to_owned(),
            version: String::new(),
            checks: serde_json::json!({}),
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

        let repos_val = repos_val?;
        let repos: Vec<RepoSummary> = repos_val
            .as_array()
            .or_else(|| repos_val.get("repos").and_then(|a| a.as_array()))
            .ok_or_else(|| BffError::upstream("invalid Cast repositories response"))?
            .iter()
            .cloned()
            .map(parse_repo_summary)
            .collect();

        let repo_names: BTreeMap<String, String> = repos
            .iter()
            .filter(|r| !r.id.is_empty() && !r.full_name.is_empty())
            .map(|r| (r.id.clone(), r.full_name.clone()))
            .collect();

        let mut runs: Vec<RunSummary> = runs_val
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

        if runs.is_empty() {
            let requests = repos
                .iter()
                .filter(|r| r.enabled)
                .map(|r| self.repo_runs(&r.full_name, None));
            let mut histories = stream::iter(requests.collect::<Vec<_>>()).buffer_unordered(4);
            while let Some(result) = histories.next().await {
                if let Ok(history) = result {
                    runs.extend(history);
                }
            }
            runs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        }

        let ov = CastOverview {
            repos,
            runs,
            readyz,
        };
        self.cache.put_json(KEY, &ov).await;
        Ok(ov)
    }

    async fn fill_missing_latest(&self, ov: &mut CastOverview) {
        let seen: BTreeSet<_> = ov.runs.iter().map(|run| run.repo.clone()).collect();
        let missing = ov
            .repos
            .iter()
            .filter(|repo| repo.enabled && !seen.contains(&repo.full_name));
        let requests = missing.map(|repo| async move {
            let key = format!("cast:latest:{}:{}", repo.id, repo.full_name);
            if let Some(latest) = self.cache.get_json::<Option<RunSummary>>(&key).await {
                return latest;
            }
            let latest = self
                .repo_runs(&repo.full_name, None)
                .await
                .ok()?
                .into_iter()
                .next();
            self.cache.put_json(key, &latest).await;
            latest
        });
        let mut latest = stream::iter(requests.collect::<Vec<_>>()).buffer_unordered(4);
        while let Some(result) = latest.next().await {
            ov.runs.extend(result);
        }
        ov.runs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    }

    async fn run_with_jobs(&self, run_id: &str) -> BffResult<RunDetail> {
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
        let jobs_override = jobs_res.ok().and_then(|v| {
            v.as_array()
                .or_else(|| v.get("jobs").and_then(|a| a.as_array()))
                .cloned()
        });
        Ok(parse_run_detail(val, jobs_override))
    }

    pub async fn run_detail(&self, run_id: &str) -> BffResult<RunDetail> {
        let mut detail = self.run_with_jobs(run_id).await?;

        // Fetch artifacts for completed jobs (GET /runs/{id}/jobs omits artifacts).
        let need_artifacts: Vec<(usize, String)> = detail
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| {
                j.artifacts.is_empty()
                    && (j.attr.starts_with("@job::")
                        || matches!(j.status.as_str(), "succeeded" | "cached" | "reused"))
            })
            .take(24)
            .map(|(idx, j)| (idx, j.id.clone()))
            .collect();
        if !need_artifacts.is_empty() {
            let futs = need_artifacts.into_iter().map(|(idx, jid)| async move {
                let items = self.job_artifacts(&jid).await.unwrap_or_default();
                (idx, items)
            });
            for (idx, items) in futures_util::future::join_all(futs).await {
                if !items.is_empty()
                    && let Some(job) = detail.jobs.get_mut(idx)
                {
                    job.artifacts = items;
                }
            }
        }
        Ok(detail)
    }

    pub async fn repo_runs(&self, repo: &str, branch: Option<&str>) -> BffResult<Vec<RunSummary>> {
        let hdrs = self.extra_headers();
        let mut url = format!(
            "{}/api/v1/repos/{}/runs",
            self.base_url,
            encoded_repo(repo)?
        );
        if let Some(b) = branch.filter(|s| !s.is_empty()) {
            url.push_str("?branch=");
            url.push_str(&encode_segment(b));
        }
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        let arr = val
            .as_array()
            .or_else(|| val.get("runs").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        let mut runs: Vec<RunSummary> = arr
            .into_iter()
            .map(|raw| {
                let mut run = parse_run_summary(raw);
                if run.repo.is_empty() || run.repo == run.repo_id {
                    run.repo = repo.to_owned();
                }
                run
            })
            .collect();
        runs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(runs)
    }

    pub async fn dispatch_run(&self, repo: &str, req: &DispatchRunReq) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/dispatch",
            self.base_url,
            encoded_repo(repo)?
        );
        let mut body = serde_json::json!({ "inputs": req.inputs });
        if let Some(r) = req
            .r#ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            body["ref"] = serde_json::Value::String(r.to_owned());
        }
        let text = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("cast:overview").await;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let run_id = parsed
            .get("run_id")
            .or_else(|| parsed.get("id"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        Ok(ActionResult {
            ok: true,
            message: format!("dispatched workflow for {repo}"),
            redirect: run_id,
        })
    }

    pub async fn trigger_ref(&self, repo: &str, req: &TriggerRefReq) -> BffResult<ActionResult> {
        let kind = match req.kind.trim().to_ascii_lowercase().as_str() {
            "push" => "push",
            "tag" => "tag",
            _ => return Err(BffError::bad_request("trigger kind must be push or tag")),
        };
        let git_ref = req.r#ref.trim();
        if git_ref.is_empty() || !is_valid_branch(git_ref) {
            return Err(BffError::bad_request("invalid branch or tag ref"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/triggers",
            self.base_url,
            encoded_repo(repo)?
        );
        let mut body = serde_json::json!({
            "kind": kind,
            "ref": git_ref,
        });
        if let Some(c) = req
            .commit
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            body["commit"] = serde_json::Value::String(c.to_owned());
        }
        let text = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("cast:overview").await;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let run_id = parsed
            .get("run_id")
            .or_else(|| parsed.get("id"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        Ok(ActionResult {
            ok: true,
            message: format!("triggered {kind} on {git_ref}"),
            redirect: run_id,
        })
    }

    pub async fn proxy_badge(
        &self,
        owner: &str,
        name: &str,
        branch: Option<&str>,
    ) -> BffResult<Response> {
        let mut url = format!(
            "{}/badge/{}/{}.svg",
            self.base_url,
            encode_segment(owner),
            encode_segment(name)
        );
        if let Some(b) = branch.filter(|s| !s.is_empty()) {
            url.push_str("?branch=");
            url.push_str(&encode_segment(b));
        }
        let mut req = self.http.get(&url);
        if let Some(h) = &self.host_header {
            req = req.header("host", h);
        }
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("badge fetch failed: {e}")))?;
        if !resp.status().is_success() {
            let st = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(st, &text));
        }
        let svg = resp.bytes().await.unwrap_or_default();
        let mut out = Response::new(Body::from(svg));
        out.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("image/svg+xml"),
        );
        out.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        Ok(out)
    }

    pub async fn run_manifests(&self, run_id: &str) -> BffResult<Vec<RunManifest>> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/manifests",
            self.base_url,
            encode_segment(run_id)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        Ok(parse_run_manifests(val))
    }

    pub async fn job_artifacts(&self, job_id: &str) -> BffResult<Vec<ArtifactItem>> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/jobs/{}/artifacts",
            self.base_url,
            encode_segment(job_id)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        let arr = val
            .as_array()
            .or_else(|| val.get("artifacts").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(parse_artifacts_list(job_id, &arr))
    }

    pub async fn job_attempts(&self, job_id: &str) -> BffResult<Vec<JobAttempt>> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/jobs/{}/attempts",
            self.base_url,
            encode_segment(job_id)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        let arr = val
            .as_array()
            .or_else(|| val.get("attempts").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr.into_iter().map(parse_job_attempt).collect())
    }

    pub async fn attempt_observations(
        &self,
        attempt_id: &str,
    ) -> BffResult<Vec<AttemptObservation>> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/attempts/{}/observations",
            self.base_url,
            encode_segment(attempt_id)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        let arr = val
            .as_array()
            .or_else(|| val.get("observations").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr.into_iter().map(parse_attempt_observation).collect())
    }

    pub async fn metrics(&self) -> CastMetrics {
        let host = self.host_header.as_deref().unwrap_or("cast.bresilla.com");
        let mut req = self
            .http
            .get(&self.metrics_url)
            .timeout(Duration::from_secs(5))
            .header("host", host);
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let Ok(resp) = req.send().await else {
            return CastMetrics::default();
        };
        if !resp.status().is_success() {
            return CastMetrics::default();
        }
        let Ok(text) = resp.text().await else {
            return CastMetrics::default();
        };
        parse_prometheus_metrics(&text)
    }

    /// Streams Cast's `/api/v1/feed?wait=20s` long-poll changes as SSE `feed` events.
    pub async fn stream_feed_sse(
        &self,
    ) -> Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>> + use<>> {
        let stream_http = self.stream_http.clone();
        let base_url = self.base_url.clone();
        let host_header = self.host_header.clone();
        let token_path = self.token.path().map(PathBuf::from);
        let cache = self.cache.clone();

        let stream = async_stream::stream! {
            let token_loader = TokenFileLoader::new(token_path);
            let mut cursor: Option<String> = None;
            loop {
                let mut url = format!("{base_url}/api/v1/feed?wait=20s");
                if let Some(ref seq) = cursor {
                    url.push_str("&since=");
                    url.push_str(&encode_segment(seq));
                }
                let mut req = stream_http.get(&url);
                if let Some(ref h) = host_header {
                    req = req.header("host", h);
                }
                if let Some(bearer) = token_loader.get() {
                    req = req.bearer_auth(bearer);
                }
                match req.send().await {
                    Ok(resp) if resp.status().is_success() => {
                        let text = resp.text().await.unwrap_or_default();
                        let val: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                        let next_seq = val
                            .get("seq")
                            .or_else(|| val.get("cursor"))
                            .or_else(|| val.get("last_id"))
                            .and_then(|v| {
                                v.as_str()
                                    .map(str::to_owned)
                                    .or_else(|| v.as_u64().map(|n| n.to_string()))
                            });
                        let has_events = val
                            .get("events")
                            .and_then(|a| a.as_array())
                            .is_some_and(|a| !a.is_empty())
                            || val.as_array().is_some_and(|a| !a.is_empty())
                            || (next_seq.is_some() && next_seq != cursor);
                        if let Some(s) = next_seq {
                            cursor = Some(s);
                        }
                        if has_events {
                            cache.invalidate("cast:overview").await;
                            let ev = FeedEvent {
                                seq: cursor.clone(),
                                kind: "update".to_owned(),
                            };
                            yield Ok(
                                SseEvent::default()
                                    .event("feed")
                                    .data(serde_json::to_string(&ev).unwrap_or_default()),
                            );
                        } else {
                            let ev = FeedEvent {
                                seq: cursor.clone(),
                                kind: "heartbeat".to_owned(),
                            };
                            yield Ok(
                                SseEvent::default()
                                    .event("feed")
                                    .data(serde_json::to_string(&ev).unwrap_or_default()),
                            );
                        }
                    }
                    Ok(resp) if resp.status() == StatusCode::NOT_FOUND => {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        cache.invalidate("cast:overview").await;
                        let ev = FeedEvent {
                            seq: None,
                            kind: "poll".to_owned(),
                        };
                        yield Ok(
                            SseEvent::default()
                                .event("feed")
                                .data(serde_json::to_string(&ev).unwrap_or_default()),
                        );
                    }
                    _ => {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        };
        Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
    }

    pub async fn add_repo(&self, req: &AddRepoReq) -> BffResult<ActionResult> {
        let url_trimmed = req.url.trim();
        let branch = if req.branch.trim().is_empty() {
            "main"
        } else {
            req.branch.trim()
        };
        let interval = if req.poll_interval == 0 {
            60
        } else {
            req.poll_interval
        };
        let Some((owner, name)) = parse_repo_owner_name_from_url(url_trimmed) else {
            return Err(BffError::bad_request(
                "needs a git URL (https://, ssh:// or git@host:path), a branch, and 30 to 86400 seconds",
            ));
        };
        if !is_valid_git_url(url_trimmed)
            || !is_valid_branch(branch)
            || !(30..=86_400).contains(&interval)
        {
            return Err(BffError::bad_request(
                "needs a git URL (https://, ssh:// or git@host:path), a branch, and 30 to 86400 seconds",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/repos", self.base_url);
        let body = serde_json::json!({
            "owner": owner,
            "name": name,
            "url": url_trimmed,
            "default_branch": branch,
            "poll_interval": interval,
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
            message: format!("added {owner}/{name}; Cast checks it now"),
            redirect: None,
        })
    }

    pub async fn set_repo_enabled(&self, repo: &str, enabled: bool) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/repos/{}", self.base_url, encoded_repo(repo)?);
        let body = serde_json::json!({ "enabled": enabled });
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("{repo} {}", if enabled { "enabled" } else { "disabled" }),
            redirect: None,
        })
    }

    pub async fn remove_repo(&self, repo: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/repos/{}", self.base_url, encoded_repo(repo)?);
        let disable_body = serde_json::json!({ "enabled": false });
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&disable_body),
            &hdrs,
        )
        .await;
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("removed {repo}"),
            redirect: None,
        })
    }

    pub async fn get_repo_rules(&self, repo: &str) -> BffResult<RepoSettingsPayload> {
        let hdrs = self.extra_headers();
        let settings_url = format!(
            "{}/api/v1/repos/{}/settings",
            self.base_url,
            encoded_repo(repo)?
        );
        let (raw, caches) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &settings_url,
                None,
                &hdrs,
            ),
            self.get_repo_caches(repo),
        );
        let raw = raw?;
        let mut payload = parse_repo_settings(raw);
        payload.allowed_caches = caches.unwrap_or_default();
        Ok(payload)
    }

    pub async fn save_repo_rules(
        &self,
        repo: &str,
        rules: &RepoRulesConfig,
    ) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/settings",
            self.base_url,
            encoded_repo(repo)?
        );
        let body = serde_json::to_value(rules).map_err(|e| BffError::internal(e.to_string()))?;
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
            message: "rules saved; .cast.lua takes precedence when present".to_owned(),
            redirect: None,
        })
    }

    pub async fn get_repo_caches(&self, repo: &str) -> BffResult<Vec<String>> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/caches",
            self.base_url,
            encoded_repo(repo)?
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        let arr = val
            .as_array()
            .or_else(|| val.get("caches").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect())
    }

    pub async fn set_repo_caches(&self, repo: &str, caches: &[String]) -> BffResult<ActionResult> {
        if caches.is_empty() || caches.len() > 32 {
            return Err(BffError::bad_request("list between 1 and 32 caches"));
        }
        if !caches.iter().all(|c| validate_cache_name(c)) {
            return Err(BffError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/caches",
            self.base_url,
            encoded_repo(repo)?
        );
        let body = serde_json::json!({ "caches": caches });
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
            message: format!("allowed caches: {}", caches.join(" ")),
            redirect: None,
        })
    }

    pub async fn clear_repo_caches(&self, repo: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/caches",
            self.base_url,
            encoded_repo(repo)?
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: "allowed caches reset to the server default".to_owned(),
            redirect: None,
        })
    }

    pub async fn trigger_run(&self, req: &TriggerRunReq) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let repo_path = encoded_repo(&req.repo)?;
        let url = format!("{}/api/v1/repos/{repo_path}/trigger", self.base_url);
        let body = serde_json::json!({
            "branch": req.branch,
            "commit": req.commit,
        });
        let text = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("cast:overview").await;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let action = parsed
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("started");
        let run_id = parsed
            .get("run_id")
            .or_else(|| parsed.get("id"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let msg = if action == "active" {
            "build: already active".to_owned()
        } else {
            format!("build: {action}")
        };
        Ok(ActionResult {
            ok: true,
            message: msg,
            redirect: run_id,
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
            message: format!("stopped build {}", &run_id[..run_id.len().min(8)]),
            redirect: None,
        })
    }

    pub async fn cancel_all_runs(&self) -> BffResult<ActionResult> {
        self.cache.invalidate("cast:overview").await;
        let ov = self.overview().await?;
        let active: Vec<String> = ov
            .runs
            .into_iter()
            .filter(|r| is_active_status(&r.status))
            .map(|r| r.id)
            .collect();
        let count = active.len();
        for id in active {
            let _ = self.cancel_run(&id).await;
        }
        self.cache.invalidate("cast:overview").await;
        let message = if count == 0 {
            "no active builds".to_owned()
        } else {
            format!("stopped {count} active build(s)")
        };
        Ok(ActionResult {
            ok: true,
            message,
            redirect: None,
        })
    }

    pub async fn restart_run(&self, run_id: &str) -> BffResult<ActionResult> {
        if let Ok(detail) = self.run_detail(run_id).await
            && is_active_status(&detail.run.status)
        {
            return Ok(ActionResult {
                ok: true,
                message: format!("build already {}", detail.run.status),
                redirect: Some(detail.run.id),
            });
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/restart",
            self.base_url,
            encode_segment(run_id)
        );
        let text =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("cast:overview").await;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let next_id = parsed
            .get("id")
            .or_else(|| parsed.get("run_id"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        Ok(ActionResult {
            ok: true,
            message: "build: restart sent".to_owned(),
            redirect: next_id,
        })
    }

    pub async fn set_run_priority(&self, run_id: &str, priority: i32) -> BffResult<ActionResult> {
        if !(-100..=100).contains(&priority) {
            return Err(BffError::bad_request(
                "priority must be between -100 and 100",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/priority",
            self.base_url,
            encode_segment(run_id)
        );
        let body = serde_json::json!({ "priority": priority });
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
            message: format!(
                "set priority {priority} for build {}",
                &run_id[..run_id.len().min(8)]
            ),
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
        let text =
            send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        Ok(tail_lines(&text, 2000))
    }

    pub async fn run_log(&self, run_id: &str) -> BffResult<String> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/log",
            self.base_url,
            encode_segment(run_id)
        );
        let text =
            send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        Ok(tail_lines(&text, 2000))
    }

    pub async fn download_artifact(&self, job_id: &str, name: &str) -> BffResult<Response> {
        let url = format!(
            "{}/api/v1/jobs/{}/artifacts/{}",
            self.base_url,
            encode_segment(job_id),
            encode_segment(name)
        );
        let mut req = self.stream_http.get(&url);
        if let Some(h) = &self.host_header {
            req = req.header("host", h);
        }
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("artifact fetch failed: {e}")))?;
        if !resp.status().is_success() {
            let st = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(st, &text));
        }
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let body = Body::from_stream(resp.bytes_stream());
        let mut out = Response::new(body);
        if let Ok(hv) = HeaderValue::from_str(&ct) {
            out.headers_mut().insert(header::CONTENT_TYPE, hv);
        }
        let safe_disp = name.replace(['"', '\r', '\n'], "_");
        if let Ok(hv) = HeaderValue::from_str(&format!("attachment; filename=\"{safe_disp}\"")) {
            out.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
        }
        Ok(out)
    }

    pub async fn download_job_nar(&self, job_id: &str, format: &str) -> BffResult<Response> {
        let url = format!(
            "{}/api/v1/jobs/{}/nar?format={}",
            self.base_url,
            encode_segment(job_id),
            encode_segment(format)
        );
        let mut req = self.stream_http.get(&url);
        if let Some(h) = &self.host_header {
            req = req.header("host", h);
        }
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("output download failed: {e}")))?;
        if !resp.status().is_success() {
            let st = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(st, &text));
        }
        let default_ct = if format == "tar" {
            "application/x-tar"
        } else {
            "application/zstd"
        };
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or(default_ct)
            .to_owned();
        let body = Body::from_stream(resp.bytes_stream());
        let mut out = Response::new(body);
        if let Ok(hv) = HeaderValue::from_str(&ct) {
            out.headers_mut().insert(header::CONTENT_TYPE, hv);
        }
        let ext = if format == "tar" { "tar" } else { "nar.zst" };
        let short_id = &job_id[..job_id.len().min(12)];
        let filename = format!("job-{short_id}.{ext}");
        if let Ok(hv) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
            out.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
        }
        Ok(out)
    }

    /// Proxies Cast's SSE or plain-text log stream and emits decoded UTF-8 `LogStreamEvent` frames.
    pub async fn stream_log_sse(
        &self,
        kind: &str,
        id: &str,
    ) -> BffResult<Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>> + use<>>>
    {
        let (sse_path, text_path) = if kind == "run" {
            (
                format!(
                    "{}/api/v1/runs/{}/log/stream",
                    self.base_url,
                    encode_segment(id)
                ),
                format!(
                    "{}/api/v1/runs/{}/log?follow=true",
                    self.base_url,
                    encode_segment(id)
                ),
            )
        } else {
            (
                format!(
                    "{}/api/v1/jobs/{}/log/stream",
                    self.base_url,
                    encode_segment(id)
                ),
                format!(
                    "{}/api/v1/jobs/{}/log?follow=true",
                    self.base_url,
                    encode_segment(id)
                ),
            )
        };

        let mut req = self
            .stream_http
            .get(&sse_path)
            .header("accept", "text/event-stream");
        if let Some(h) = &self.host_header {
            req = req.header("host", h);
        }
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let mut resp = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("log stream connect failed: {e}")))?;

        let mut is_plain_stream = false;
        if resp.status() == StatusCode::NOT_FOUND {
            let mut fallback = self
                .stream_http
                .get(&text_path)
                .header("accept", "text/plain");
            if let Some(h) = &self.host_header {
                fallback = fallback.header("host", h);
            }
            if let Some(bearer) = self.token.get() {
                fallback = fallback.bearer_auth(bearer);
            }
            resp = fallback
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("log stream connect failed: {e}")))?;
            is_plain_stream = true;
        }

        if !resp.status().is_success() {
            let st = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(st, &text));
        }

        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !ct.contains("text/event-stream") {
            is_plain_stream = true;
        }

        let mut byte_stream = resp.bytes_stream();
        let stream = async_stream::stream! {
            if is_plain_stream {
                let reset = LogStreamEvent::Reset { offset: 0, truncated: false };
                yield Ok(SseEvent::default().event("log").data(serde_json::to_string(&reset).unwrap_or_default()));
                while let Some(item) = byte_stream.next().await {
                    let Ok(bytes) = item else {
                        let ev = LogStreamEvent::Error { error: "upstream stream closed".to_owned() };
                        yield Ok(SseEvent::default().event("log").data(serde_json::to_string(&ev).unwrap_or_default()));
                        break;
                    };
                    let chunk = String::from_utf8_lossy(&bytes).into_owned();
                    if !chunk.is_empty() {
                        let ev = LogStreamEvent::Data { chunk };
                        yield Ok(SseEvent::default().event("log").data(serde_json::to_string(&ev).unwrap_or_default()));
                    }
                }
                let done = LogStreamEvent::Done;
                yield Ok(SseEvent::default().event("log").data(serde_json::to_string(&done).unwrap_or_default()));
                return;
            }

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
            default_systems: self.default_systems.clone(),
            check_results: self.snapshot_checks(),
        })
    }

    pub async fn save_builder(&self, req: &BuilderInput) -> BffResult<ActionResult> {
        let name = req.name.trim();
        let address = req.address.trim();
        let user = if req.user.trim().is_empty() {
            "cast-worker"
        } else {
            req.user.trim()
        };
        let features_joined = req.features.join(",");
        if !is_valid_builder_name(name)
            || !is_valid_address(address)
            || !is_valid_builder_name(user)
            || !is_valid_features(&features_joined)
        {
            return Err(BffError::bad_request(
                "names: a-z 0-9 -; jobs and speed: numbers",
            ));
        }
        let supplied_key: String = req
            .host_key
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        if !supplied_key.is_empty() && !is_valid_host_key(&supplied_key) {
            return Err(BffError::bad_request(
                "Enter an SSH host public key in OpenSSH format.",
            ));
        }
        let existing = self.builders().await.ok();
        let old = existing
            .as_ref()
            .and_then(|s| s.builders.iter().find(|b| b.name == name));
        let host_key = if !supplied_key.is_empty() {
            supplied_key
        } else {
            old.map(|b| b.host_key.clone()).unwrap_or_default()
        };
        let mut systems: BTreeSet<String> = existing
            .as_ref()
            .map(|s| {
                s.systems
                    .iter()
                    .filter(|sa| sa.builder_name == name)
                    .map(|sa| sa.system.clone())
                    .collect()
            })
            .unwrap_or_default();
        for sys in &req.systems {
            let trimmed = sys.trim();
            if is_valid_system(trimmed) {
                systems.insert(trimmed.to_owned());
            }
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/builders", self.base_url);
        let body = serde_json::json!({
            "name": name,
            "address": address,
            "user": user,
            "jobs": req.jobs.max(1),
            "speed": req.speed.max(1),
            "features": req.features,
            "systems": systems.into_iter().collect::<Vec<_>>(),
            "host_key": host_key,
            "enabled": req.enabled,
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
        Ok(ActionResult {
            ok: true,
            message: format!("saved {name}"),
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
            message: format!("removed {name}"),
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
        match send_text_with_token(&self.ssh_http, &self.token, Method::POST, &url, None, &hdrs)
            .await
        {
            Ok(text) => {
                let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                let res = parsed
                    .get("status")
                    .or_else(|| parsed.get("result"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("reachable")
                    .to_owned();
                self.record_check(format!("machine:{name}"), &res);
                Ok(ActionResult {
                    ok: true,
                    message: format!("checked {name}: {res}"),
                    redirect: None,
                })
            }
            Err(err) => {
                self.record_check(
                    format!("machine:{name}"),
                    format!("failed: {}", err.0.message),
                );
                Err(err)
            }
        }
    }

    pub async fn refresh_hostkey(&self, name: &str) -> BffResult<HostkeyCandidateResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/hostkey",
            self.base_url,
            encode_segment(name)
        );
        let text =
            send_text_with_token(&self.ssh_http, &self.token, Method::POST, &url, None, &hdrs)
                .await?;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let candidate = parsed
            .get("candidate")
            .or_else(|| parsed.get("host_key"))
            .or_else(|| parsed.get("key"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_owned();
        let saved = parsed
            .get("saved")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let message = if saved {
            format!("saved {name}'s host key")
        } else if !candidate.is_empty() {
            format!("fetched candidate host key for {name} (not saved — verify and trust)")
        } else {
            format!("no candidate host key returned for {name}")
        };
        Ok(HostkeyCandidateResult {
            builder: name.to_owned(),
            candidate,
            saved,
            message,
        })
    }

    pub async fn inspect_builder(&self, name: &str) -> BffResult<BuilderInspectResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/inspect",
            self.base_url,
            encode_segment(name)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.ssh_http,
            &self.token,
            Method::POST,
            &url,
            None,
            &hdrs,
        )
        .await?;
        Ok(parse_builder_inspect(val))
    }

    pub async fn get_builder_policy(&self, name: &str) -> BffResult<BuilderPolicy> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/policy",
            self.base_url,
            encode_segment(name)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        Ok(parse_builder_policy(&val))
    }

    pub async fn put_builder_policy(
        &self,
        name: &str,
        policy: &BuilderPolicy,
    ) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/policy",
            self.base_url,
            encode_segment(name)
        );
        let body = serde_json::json!({
            "trusted": policy.trusted,
            "labels": policy.labels,
            "slots": policy.slots,
        });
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
            message: format!("policy saved for {name}"),
            redirect: None,
        })
    }

    pub async fn job_probe_builder(&self, name: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/job-probe",
            self.base_url,
            encode_segment(name)
        );
        let text =
            send_text_with_token(&self.ssh_http, &self.token, Method::POST, &url, None, &hdrs)
                .await?;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let detail = parsed
            .get("status")
            .or_else(|| parsed.get("message"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("ok");
        self.record_check(format!("machine:{name}"), format!("ci-probe: {detail}"));
        Ok(ActionResult {
            ok: true,
            message: format!("CI job probe on {name}: {detail}"),
            redirect: None,
        })
    }

    pub async fn cancel_probe(&self, name: &str, system: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/probe/{}/cancel",
            self.base_url,
            encode_segment(name),
            encode_segment(system)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.record_check(format!("system:{system}"), "cancelled");
        Ok(ActionResult {
            ok: true,
            message: format!("cancelled probe for {system} on {name}"),
            redirect: None,
        })
    }

    pub async fn list_pins(&self) -> BffResult<Vec<PinClaim>> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/pins", self.base_url);
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await
        .unwrap_or_else(|_| serde_json::json!([]));
        let arr = val
            .as_array()
            .or_else(|| val.get("pins").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr.into_iter().map(parse_pin_claim).collect())
    }

    pub async fn delete_pin(&self, key: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/pins/{}", self.base_url, encode_segment(key));
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("released pin claim '{key}'"),
            redirect: None,
        })
    }

    pub async fn transfer_pin(&self, key: &str, repo: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/pins/{}/transfer",
            self.base_url,
            encode_segment(key)
        );
        let body = serde_json::json!({ "repo": repo });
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
            message: format!("transferred pin '{key}' to {repo}"),
            redirect: None,
        })
    }

    pub async fn probe_builder(
        &self,
        name: &str,
        system: &str,
        emulated_on: Option<&str>,
    ) -> BffResult<ActionResult> {
        let native_system = emulated_on.unwrap_or(system);
        let mode = if emulated_on.is_some_and(|e| e != system) {
            "emulated"
        } else {
            "native"
        };
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/builders/{}/probe",
            self.base_url,
            encode_segment(name)
        );
        let body = serde_json::json!({
            "system": system,
            "native_system": native_system,
            "mode": mode,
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
        self.record_check(format!("system:{system}"), "queued");
        Ok(ActionResult {
            ok: true,
            message: format!("verification queued for {system} on {name}"),
            redirect: None,
        })
    }

    pub async fn verify_system(&self, system: &str, is_test: bool) -> BffResult<ActionResult> {
        let state = self.builders().await?;
        let assigned = state
            .systems
            .iter()
            .find(|s| s.system == system)
            .map(|s| s.builder_name.clone())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| BffError::bad_request(format!("{system} has no assigned builder")))?;
        let inspected = self.inspect_builder(&assigned).await.unwrap_or_default();
        let emulated_on = inspected
            .package_system
            .as_deref()
            .filter(|ps| *ps != system);
        let _ = self.probe_builder(&assigned, system, emulated_on).await?;
        let label = if is_test {
            "test build"
        } else {
            "verification"
        };
        Ok(ActionResult {
            ok: true,
            message: format!("{label} queued for {system} on {assigned}"),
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
        match send_text_with_token(
            &self.http,
            &self.token,
            Method::PUT,
            &url,
            Some(&body),
            &hdrs,
        )
        .await
        {
            Ok(_) => {}
            Err(err) if err.0.status == 404 || err.0.status == 405 => {
                // Fallback to updating builder records directly as in legacy CastHttpBackend.
                let state = self.builders().await?;
                for b in state.builders {
                    let has = b.systems.iter().any(|s| s == system);
                    let should_have = b.name == req.builder_name;
                    if has == should_have {
                        continue;
                    }
                    let mut next_systems: Vec<String> =
                        b.systems.into_iter().filter(|s| s != system).collect();
                    if should_have {
                        next_systems.push(system.to_owned());
                        next_systems.sort();
                        next_systems.dedup();
                    }
                    let builder_url = format!("{}/api/v1/builders", self.base_url);
                    let payload = serde_json::json!({
                        "name": b.name,
                        "address": b.address,
                        "user": b.user,
                        "jobs": b.jobs,
                        "speed": b.speed,
                        "features": b.features,
                        "systems": next_systems,
                        "host_key": b.host_key,
                        "enabled": b.enabled,
                    });
                    let _ = send_text_with_token(
                        &self.http,
                        &self.token,
                        Method::POST,
                        &builder_url,
                        Some(&payload),
                        &hdrs,
                    )
                    .await?;
                }
            }
            Err(err) => return Err(err),
        }
        let target = if req.builder_name.is_empty() {
            "nobody"
        } else {
            &req.builder_name
        };
        Ok(ActionResult {
            ok: true,
            message: format!("{system} builds on {target}"),
            redirect: None,
        })
    }

    pub fn list_daemon_secrets(&self) -> Vec<DaemonSecretStatus> {
        DAEMON_SECRET_FIELDS
            .iter()
            .map(|(name, label)| {
                let saved = self.secrets_dir.as_ref().is_some_and(|dir| {
                    std::fs::read_to_string(dir.join(name))
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false)
                });
                DaemonSecretStatus {
                    name: (*name).to_owned(),
                    label: (*label).to_owned(),
                    saved,
                }
            })
            .collect()
    }

    pub fn save_daemon_secrets(
        &self,
        values: &BTreeMap<String, String>,
    ) -> BffResult<ActionResult> {
        let Some(dir) = &self.secrets_dir else {
            return Err(BffError::internal("CAST_SECRETS_DIR is not configured"));
        };
        std::fs::create_dir_all(dir)
            .map_err(|e| BffError::internal(format!("create secrets dir: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }

        let mut count = 0usize;
        for (name, val) in values {
            if !DAEMON_SECRET_FIELDS.iter().any(|(k, _)| k == name) {
                return Err(BffError::bad_request(format!(
                    "Unknown secret field: {name}"
                )));
            }
            let trimmed = val.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.chars().any(char::is_whitespace) {
                return Err(BffError::bad_request(format!(
                    "Secret {name} cannot contain whitespace"
                )));
            }
            let tmp = dir.join(format!("{name}.{}.{}.tmp", std::process::id(), unix_now()));
            std::fs::write(&tmp, trimmed)
                .map_err(|e| BffError::internal(format!("write secret {name}: {e}")))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            std::fs::rename(&tmp, dir.join(name))
                .map_err(|e| BffError::internal(format!("save secret {name}: {e}")))?;
            count += 1;
        }
        if count > 0 {
            let stamp = format!("{}\n", halo_core::format::epoch_to_iso(unix_now()));
            let _ = std::fs::write(dir.join("saved"), stamp);
        }
        Ok(ActionResult {
            ok: true,
            message: if count > 0 {
                format!("saved {count}; Cast restarts with them")
            } else {
                "nothing changed".to_owned()
            },
            redirect: None,
        })
    }

    pub fn delete_daemon_secret(&self, name: &str) -> BffResult<ActionResult> {
        if !DAEMON_SECRET_FIELDS.iter().any(|(k, _)| *k == name) {
            return Err(BffError::bad_request(format!(
                "Unknown secret field: {name}"
            )));
        }
        let Some(dir) = &self.secrets_dir else {
            return Err(BffError::internal("CAST_SECRETS_DIR is not configured"));
        };
        let path = dir.join(name);
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| BffError::internal(format!("remove secret {name}: {e}")))?;
        }
        Ok(ActionResult {
            ok: true,
            message: format!("cleared {name}"),
            redirect: None,
        })
    }

    pub async fn list_secrets(&self, repo: Option<&str>) -> BffResult<Vec<SecretStatus>> {
        let hdrs = self.extra_headers();
        let scoped = repo
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != "global");
        let url = match scoped {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets",
                self.base_url,
                encoded_repo(r)?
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
            .map(|s| {
                let item_scope = opt_str_field(&s, "scope", "repo")
                    .filter(|sc| !sc.is_empty())
                    .unwrap_or_else(|| scoped.unwrap_or("global").to_owned());
                let refs = parse_string_list(s.get("refs"), Vec::new());
                let created_at = opt_ts_field(&s, "created_at", "createdAt");
                let updated_at =
                    opt_ts_field(&s, "updated_at", "updatedAt").or_else(|| created_at.clone());
                SecretStatus {
                    name: s
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    scope: item_scope,
                    refs,
                    created_at,
                    updated_at,
                    saved: s.get("saved").and_then(|b| b.as_bool()).unwrap_or(true),
                }
            })
            .collect())
    }

    pub async fn put_secret(&self, req: &PutSecretReq) -> BffResult<ActionResult> {
        let name = req.name.trim();
        if !is_valid_secret_name(name) {
            return Err(BffError::bad_request(
                "secret name must be uppercase [A-Z][A-Z0-9_]*",
            ));
        }
        if req.value.is_empty() {
            return Err(BffError::bad_request("secret value is required"));
        }
        let refs: Vec<String> = req
            .refs
            .iter()
            .map(|r| r.trim())
            .filter(|r| !r.is_empty())
            .map(str::to_owned)
            .collect();
        if refs.is_empty() {
            return Err(BffError::bad_request(
                "at least one ref glob (e.g. main, v*, or *) is required",
            ));
        }
        let hdrs = self.extra_headers();
        let scoped = req
            .repo
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != "global");
        let url = match scoped {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets/{}",
                self.base_url,
                encoded_repo(r)?,
                encode_segment(name)
            ),
            None => format!("{}/api/v1/secrets/{}", self.base_url, encode_segment(name)),
        };
        let body = serde_json::json!({
            "value": req.value,
            "refs": refs,
        });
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
            message: format!("secret '{name}' saved"),
            redirect: None,
        })
    }

    pub async fn delete_secret(&self, name: &str, repo: Option<&str>) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let scoped = repo
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != "global");
        let url = match scoped {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets/{}",
                self.base_url,
                encoded_repo(r)?,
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

fn parse_string_list(v: Option<&serde_json::Value>, fallback: Vec<String>) -> Vec<String> {
    match v.and_then(|x| x.as_array()) {
        Some(arr) => arr
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        None => fallback,
    }
}

pub fn parse_repo_settings(raw: serde_json::Value) -> RepoSettingsPayload {
    let default_branch = opt_str_field(&raw, "default_branch", "defaultBranch")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".to_owned());
    let cfg_obj = raw.get("config").and_then(|v| v.as_object());
    let tr = cfg_obj
        .and_then(|c| c.get("trigger"))
        .and_then(|v| v.as_object());
    let ca = cfg_obj
        .and_then(|c| c.get("cache"))
        .and_then(|v| v.as_object());

    let mode_raw = tr
        .and_then(|t| t.get("mode"))
        .and_then(|v| v.as_str())
        .unwrap_or("push");
    let mode = match mode_raw {
        "tag" | "push_or_tag" | "manual" => mode_raw.to_owned(),
        _ => "push".to_owned(),
    };
    let manual = tr
        .and_then(|t| t.get("manual"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let fallback_branches = parse_string_list(
        cfg_obj.and_then(|c| c.get("branches")),
        vec![default_branch.clone()],
    );
    let branches = parse_string_list(tr.and_then(|t| t.get("branches")), fallback_branches);
    let branches_ignore = parse_string_list(tr.and_then(|t| t.get("branches_ignore")), Vec::new());
    let tags = parse_string_list(tr.and_then(|t| t.get("tags")), vec!["v*".to_owned()]);
    let tags_ignore = parse_string_list(tr.and_then(|t| t.get("tags_ignore")), Vec::new());
    let paths = parse_string_list(tr.and_then(|t| t.get("paths")), Vec::new());
    let paths_ignore = parse_string_list(tr.and_then(|t| t.get("paths_ignore")), Vec::new());

    let cache_default = ca
        .and_then(|c| c.get("default"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let cache_pin = ca
        .and_then(|c| c.get("pin"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let cache_pin_name = ca
        .and_then(|c| c.get("pin_name"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("{name}-{system}")
        .to_owned();
    let cache_no_pin = parse_string_list(ca.and_then(|c| c.get("no_pin")), Vec::new());
    let cache_rules: Vec<(String, String)> = match ca.and_then(|c| c.get("rules")) {
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|pair| {
                let items = pair.as_array()?;
                if items.len() >= 2 {
                    Some((items[0].as_str()?.to_owned(), items[1].as_str()?.to_owned()))
                } else {
                    None
                }
            })
            .collect(),
        Some(serde_json::Value::Object(map)) => map
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect(),
        _ => Vec::new(),
    };

    let discovery = match cfg_obj.and_then(|c| c.get("discovery")) {
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        Some(serde_json::Value::Object(map)) => {
            if let Some(roots) = map.get("roots").and_then(|v| v.as_array()) {
                roots
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            } else {
                map.iter()
                    .filter(|(_, v)| v.as_bool().unwrap_or(false))
                    .map(|(k, _)| k.clone())
                    .collect()
            }
        }
        _ => Vec::new(),
    };

    let config = RepoRulesConfig {
        trigger: RepoRulesTrigger {
            mode,
            manual,
            branches,
            branches_ignore,
            tags,
            tags_ignore,
            paths,
            paths_ignore,
        },
        flake_dir: cfg_obj
            .and_then(|c| c.get("flake_dir"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(".")
            .to_owned(),
        attribute: cfg_obj
            .and_then(|c| c.get("attribute"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("checks")
            .to_owned(),
        lock_file: cfg_obj
            .and_then(|c| c.get("lock_file"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("flake.lock")
            .to_owned(),
        discovery,
        cache: RepoRulesCache {
            default: cache_default,
            pin: cache_pin,
            pin_name: cache_pin_name,
            no_pin: cache_no_pin,
            rules: cache_rules,
        },
    };
    let effective = raw
        .get("effective")
        .filter(|v| !v.is_null())
        .cloned()
        .or_else(|| serde_json::to_value(&config).ok());
    RepoSettingsPayload {
        default_branch,
        source: opt_str_field(&raw, "source", "source").unwrap_or_else(|| "defaults".to_owned()),
        decision: str_field(&raw, "decision", "decision"),
        error: opt_str_field(&raw, "error", "error"),
        config,
        effective,
        allowed_caches: Vec::new(),
    }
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
    let (owner, name) = crate::protocol::split_repo(&full)
        .map(|(path, leaf)| (path.to_owned(), leaf.to_owned()))
        .unwrap_or((owner, name));
    let forge = opt_str_field(&v, "forge", "forge")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "pull_based".to_owned());
    let default_branch = opt_str_field(&v, "default_branch", "defaultBranch")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".to_owned());
    RepoSummary {
        id: str_field(&v, "id", "id"),
        forge,
        owner,
        name,
        full_name: full,
        url: str_field(&v, "url", "clone_url"),
        default_branch,
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true),
        private: v.get("private").and_then(|b| b.as_bool()).unwrap_or(false),
        poll_interval: v
            .get("poll_interval")
            .or_else(|| v.get("pollInterval"))
            .and_then(|n| n.as_u64())
            .unwrap_or(60),
        created_at: ts_field(&v, "created_at", "createdAt"),
    }
}

fn parse_run_summary(v: serde_json::Value) -> RunSummary {
    let trigger = v
        .get("trigger")
        .filter(|t| t.is_object())
        .map(|t| RunTrigger {
            kind: t
                .get("kind")
                .and_then(|x| x.as_str())
                .unwrap_or("branch")
                .to_owned(),
            manual: t.get("manual").and_then(|x| x.as_bool()).unwrap_or(false),
            tag: t.get("tag").and_then(|x| x.as_str()).map(str::to_owned),
            source: t.get("source").and_then(|x| x.as_str()).map(str::to_owned),
        });
    let base_branch = opt_str_field(&v, "branch", "ref")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".to_owned());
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
        status: normalize_status(&str_field(&v, "status", "state")),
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
                .filter_map(|w| {
                    if let Some(s) = w.as_str() {
                        return Some(EvalWarning {
                            level: "warning".to_owned(),
                            message: s.to_owned(),
                            count: 1,
                        });
                    }
                    let msg = w.get("message").and_then(|s| s.as_str())?;
                    Some(EvalWarning {
                        level: w
                            .get("level")
                            .and_then(|s| s.as_str())
                            .unwrap_or("warning")
                            .to_owned(),
                        message: msg.to_owned(),
                        count: w.get("count").and_then(|n| n.as_u64()).unwrap_or(1) as u32,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_run_detail(
    val: serde_json::Value,
    jobs_override: Option<Vec<serde_json::Value>>,
) -> RunDetail {
    let run_obj = val.get("run").filter(|v| v.is_object()).unwrap_or(&val);
    let run = parse_run_summary(run_obj.clone());

    let embedded_jobs = val.get("jobs").and_then(|v| v.as_array()).cloned();
    let jobs_arr = match jobs_override {
        Some(arr) if !arr.is_empty() => arr,
        Some(arr) => embedded_jobs.unwrap_or(arr),
        None => embedded_jobs.unwrap_or_default(),
    };
    let jobs: Vec<JobDetail> = jobs_arr.into_iter().map(parse_job_detail).collect();

    let mut grouped: BTreeMap<(String, String), EvalWarning> = BTreeMap::new();
    let top_warnings = parse_warnings(
        val.get("eval_warnings")
            .or_else(|| val.get("evalWarnings"))
            .or_else(|| run_obj.get("eval_warnings"))
            .or_else(|| run_obj.get("evalWarnings")),
    );
    for w in top_warnings
        .into_iter()
        .chain(jobs.iter().flat_map(|j| j.warnings.iter().cloned()))
    {
        let key = (w.level.clone(), w.message.clone());
        grouped
            .entry(key)
            .and_modify(|e| e.count += w.count)
            .or_insert(w);
    }

    RunDetail {
        run,
        jobs,
        eval_warnings: grouped.into_values().collect(),
    }
}

fn parse_artifacts_list(job_id: &str, arr: &[serde_json::Value]) -> Vec<ArtifactItem> {
    arr.iter()
        .filter_map(|a| {
            let name = str_field(a, "name", "name");
            if name.is_empty() {
                return None;
            }
            Some(ArtifactItem {
                download_url: format!(
                    "/bff/v1/cast/jobs/{}/artifacts/{}",
                    encode_segment(job_id),
                    encode_segment(&name)
                ),
                name,
                size_bytes: a
                    .get("size_bytes")
                    .or_else(|| a.get("size"))
                    .and_then(|n| n.as_u64())
                    .unwrap_or(0),
                files: a.get("files").and_then(|n| n.as_u64()).unwrap_or(0),
                nix_linked: a
                    .get("nix_linked")
                    .or_else(|| a.get("nixLinked"))
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false),
                content_type: opt_str_field(a, "content_type", "contentType"),
            })
        })
        .collect()
}

fn parse_reused_from(v: Option<&serde_json::Value>) -> Option<ReusedFrom> {
    let raw = v?;
    if raw.is_null() {
        return None;
    }
    if let Some(s) = raw.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(ReusedFrom {
            run_id: None,
            job_id: Some(s.to_owned()),
            log_id: None,
        });
    }
    if let Some(obj) = raw.as_object() {
        let run_id = obj
            .get("run_id")
            .or_else(|| obj.get("runId"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let job_id = obj
            .get("job_id")
            .or_else(|| obj.get("jobId"))
            .or_else(|| obj.get("id"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let log_id = obj
            .get("log_id")
            .or_else(|| obj.get("logId"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if run_id.is_some() || job_id.is_some() || log_id.is_some() {
            return Some(ReusedFrom {
                run_id,
                job_id,
                log_id,
            });
        }
    }
    None
}

fn parse_job_detail(v: serde_json::Value) -> JobDetail {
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
        .map(|arr| parse_artifacts_list(&id, arr))
        .unwrap_or_default();
    let raw_status = normalize_status(&str_field(&v, "status", "state"));
    let reused_from = parse_reused_from(v.get("reused_from").or_else(|| v.get("reusedFrom")));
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
        attr: opt_str_field(&v, "attr", "attribute")
            .or_else(|| opt_str_field(&v, "name", "name"))
            .unwrap_or_default(),
        source_attr: opt_str_field(&v, "source_attr", "sourceAttr"),
        recipe: opt_str_field(&v, "recipe", "recipe"),
        system: str_field(&v, "system", "system"),
        status,
        cached,
        reused_from,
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
        attempts: v.get("attempts").and_then(|n| n.as_u64()).unwrap_or(1) as u32,
        log_id: opt_str_field(&v, "log_id", "logId"),
        error: opt_str_field(&v, "error", "error"),
        warnings: parse_warnings(v.get("warnings")),
    }
}

fn parse_run_manifests(val: serde_json::Value) -> Vec<RunManifest> {
    let items: Vec<serde_json::Value> = if let Some(arr) = val.as_array() {
        arr.clone()
    } else if let Some(arr) = val.get("manifests").and_then(|a| a.as_array()) {
        arr.clone()
    } else if val.is_object() {
        vec![val]
    } else {
        Vec::new()
    };
    items
        .into_iter()
        .map(|m| {
            let jobs = m
                .get("jobs")
                .or_else(|| m.get("entries"))
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|j| ManifestJobEntry {
                            attr: opt_str_field(j, "attr", "attribute")
                                .or_else(|| opt_str_field(j, "name", "name"))
                                .unwrap_or_default(),
                            system: str_field(j, "system", "system"),
                            blocked_reason: opt_str_field(j, "blocked_reason", "blockedReason"),
                            candidates: parse_string_list(j.get("candidates"), Vec::new()),
                            alias_of: opt_str_field(j, "alias_of", "aliasOf"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            RunManifest {
                id: str_field(&m, "id", "id"),
                lock_sha256: opt_str_field(&m, "lock_sha256", "lockSha256"),
                disallowed_caches: parse_string_list(
                    m.get("disallowed_caches")
                        .or_else(|| m.get("disallowedCaches")),
                    Vec::new(),
                ),
                empty_reason: opt_str_field(&m, "empty_reason", "emptyReason"),
                jobs,
                raw: Some(m),
            }
        })
        .collect()
}

fn parse_job_attempt(v: serde_json::Value) -> JobAttempt {
    JobAttempt {
        id: str_field(&v, "id", "id"),
        ordinal: v
            .get("ordinal")
            .or_else(|| v.get("attempt"))
            .and_then(|n| n.as_u64())
            .unwrap_or(1) as u32,
        mode: opt_str_field(&v, "mode", "execution_mode").unwrap_or_default(),
        status: normalize_status(&str_field(&v, "status", "state")),
        builder: opt_str_field(&v, "builder", "builder_name"),
        started_at: opt_ts_field(&v, "started_at", "startedAt"),
        finished_at: opt_ts_field(&v, "finished_at", "finishedAt"),
        duration_ms: v
            .get("duration_ms")
            .or_else(|| v.get("durationMs"))
            .and_then(|n| n.as_u64()),
        error: opt_str_field(&v, "error", "last_error"),
    }
}

fn parse_attempt_observation(v: serde_json::Value) -> AttemptObservation {
    let host = str_field(&v, "host", "hostname");
    let port = v.get("port").and_then(|n| n.as_u64()).map(|p| p as u16);
    let endpoint = opt_str_field(&v, "endpoint", "target")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| match port {
            Some(p) if !host.is_empty() => format!("{host}:{p}"),
            _ => host.clone(),
        });
    AttemptObservation {
        id: str_field(&v, "id", "id"),
        endpoint,
        host,
        port,
        protocol: opt_str_field(&v, "protocol", "proto").unwrap_or_default(),
        kind: opt_str_field(&v, "kind", "type").unwrap_or_default(),
        authorized: v
            .get("authorized")
            .or_else(|| v.get("allowed"))
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        count: v.get("count").and_then(|n| n.as_u64()).unwrap_or(1),
        seen_at: opt_ts_field(&v, "seen_at", "created_at"),
    }
}

fn parse_builder_inspect(val: serde_json::Value) -> BuilderInspectResult {
    let prof = val.get("profile").unwrap_or(&val);
    let pkg_sys = prof
        .get("package_system")
        .or_else(|| val.get("package_system"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let profile = BuilderProfile {
        package_system: pkg_sys.clone(),
        nix_version: prof
            .get("nix_version")
            .or_else(|| val.get("nix_version"))
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        cores: prof
            .get("cores")
            .or_else(|| val.get("cores"))
            .and_then(|n| n.as_u64())
            .map(|n| n as u32),
        max_jobs: prof
            .get("max_jobs")
            .or_else(|| val.get("max_jobs"))
            .and_then(|n| n.as_u64())
            .map(|n| n as u32),
    };

    let inv = val.get("inventory").unwrap_or(&val);
    let inventory = BuilderInventory {
        processors_total: inv
            .get("processors_total")
            .or_else(|| inv.get("processors"))
            .and_then(|n| n.as_u64())
            .map(|n| n as u32),
        processors_online: inv
            .get("processors_online")
            .and_then(|n| n.as_u64())
            .map(|n| n as u32),
        memory_total_bytes: inv.get("memory_total_bytes").and_then(|n| n.as_u64()),
        memory_available_bytes: inv.get("memory_available_bytes").and_then(|n| n.as_u64()),
        store_total_bytes: inv.get("store_total_bytes").and_then(|n| n.as_u64()),
        store_free_bytes: inv.get("store_free_bytes").and_then(|n| n.as_u64()),
        store_used_bytes: inv.get("store_used_bytes").and_then(|n| n.as_u64()),
    };

    let parse_cache_obj = |name: String, obj: &serde_json::Value| BuilderCacheStats {
        name: opt_str_field(obj, "name", "cache")
            .filter(|s| !s.is_empty())
            .unwrap_or(name),
        bytes: obj.get("bytes").and_then(|n| n.as_u64()).unwrap_or(0),
        limit_bytes: obj
            .get("limit_bytes")
            .or_else(|| obj.get("max_bytes"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
        entries: obj.get("entries").and_then(|n| n.as_u64()).unwrap_or(0),
        evicted_entries: obj
            .get("evicted_entries")
            .or_else(|| obj.get("evicted_count"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
        evicted_bytes: obj
            .get("evicted_bytes")
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
    };

    let caches = match val.get("caches") {
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .enumerate()
            .map(|(idx, c)| parse_cache_obj(format!("cache-{idx}"), c))
            .collect(),
        Some(serde_json::Value::Object(map)) => {
            if map.contains_key("bytes") || map.contains_key("entries") {
                vec![parse_cache_obj(
                    "default".to_owned(),
                    &serde_json::Value::Object(map.clone()),
                )]
            } else {
                map.iter()
                    .map(|(k, v)| parse_cache_obj(k.clone(), v))
                    .collect()
            }
        }
        _ => Vec::new(),
    };

    BuilderInspectResult {
        package_system: pkg_sys,
        profile,
        inventory,
        caches,
    }
}

fn parse_builder_policy(val: &serde_json::Value) -> BuilderPolicy {
    let obj = val.get("policy").filter(|v| v.is_object()).unwrap_or(val);
    BuilderPolicy {
        trusted: obj
            .get("trusted")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        labels: parse_string_list(obj.get("labels"), Vec::new()),
        slots: obj
            .get("slots")
            .or_else(|| obj.get("ci_slots"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0) as u32,
    }
}

fn parse_pin_claim(v: serde_json::Value) -> PinClaim {
    PinClaim {
        key: opt_str_field(&v, "key", "pin")
            .or_else(|| opt_str_field(&v, "name", "id"))
            .unwrap_or_default(),
        repo: opt_str_field(&v, "repo", "owner_repo").unwrap_or_default(),
        cache: opt_str_field(&v, "cache", "target_cache"),
        pin_name: opt_str_field(&v, "pin_name", "pinName"),
        store_path: opt_str_field(&v, "store_path", "storePath"),
        updated_at: opt_ts_field(&v, "updated_at", "created_at"),
    }
}

/// Parses Prometheus text exposition metrics from Cast's `/metrics` endpoint.
pub fn parse_prometheus_metrics(text: &str) -> CastMetrics {
    let mut m = CastMetrics {
        available: true,
        ..Default::default()
    };
    let mut parsed_any = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((lhs, val_part)) = line.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let Ok(val) = val_part.trim().parse::<f64>() else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        let lhs = lhs.trim();
        let (metric_name, labels_str) = match lhs.split_once('{') {
            Some((name, rest)) => (name.trim(), rest.trim_end_matches('}')),
            None => (lhs, ""),
        };
        parsed_any = true;
        let status_label = extract_prom_label(labels_str, "status")
            .or_else(|| extract_prom_label(labels_str, "state"));
        let int_val = val.max(0.0).round() as u64;
        match metric_name {
            "cast_runs_total" | "runs_total" => {
                m.runs_total = m.runs_total.saturating_add(int_val);
                if let Some(st) = status_label {
                    *m.runs_by_status.entry(st).or_default() += int_val;
                }
            }
            "cast_jobs_total" | "jobs_total" => {
                m.jobs_total = m.jobs_total.saturating_add(int_val);
                if let Some(st) = status_label {
                    *m.jobs_by_status.entry(st).or_default() += int_val;
                }
            }
            "cast_publish_queue_pending" | "publish_queue_pending" => {
                m.publish_queue_pending = int_val;
            }
            "cast_s3_storage_configured" | "s3_storage_configured" => {
                m.s3_storage_configured = val >= 0.5;
            }
            _ => {}
        }
    }
    m.available = parsed_any;
    m
}

fn extract_prom_label(labels: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=\"");
    let start = labels.find(&prefix)? + prefix.len();
    let rest = &labels[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

fn parse_builder(v: serde_json::Value) -> BuilderSummary {
    BuilderSummary {
        id: str_field(&v, "id", "id"),
        name: str_field(&v, "name", "name"),
        address: str_field(&v, "address", "host"),
        user: opt_str_field(&v, "user", "user")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "cast-worker".to_owned()),
        jobs: v
            .get("jobs")
            .or_else(|| v.get("max_jobs"))
            .and_then(|n| n.as_u64())
            .unwrap_or(4) as u32,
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
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(false),
        host_key: str_field(&v, "host_key", "hostKey"),
        last_check: opt_ts_field(&v, "last_check", "lastCheck"),
        last_error: opt_str_field(&v, "last_error", "lastError"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use halo_plugin::bff::HostAuth;
    use serde_json::json;

    struct TestAuth;

    impl HostAuth for TestAuth {
        fn resolve_identity(&self, headers: &HeaderMap) -> Identity {
            let user = headers
                .get("x-user")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let roles: BTreeSet<String> = headers
                .get("x-roles")
                .and_then(|v| v.to_str().ok())
                .map(|s| {
                    s.split(',')
                        .filter(|x| !x.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            Identity { user, roles }
        }

        fn check_same_origin(&self, _headers: &HeaderMap) -> BffResult<()> {
            Ok(())
        }

        fn verify_csrf(&self, _headers: &HeaderMap) -> bool {
            true
        }
    }

    async fn spawn_router(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn truncated_global_history_fills_only_missing_repositories() {
        let upstream = Router::new().route(
            "/api/v1/repos/{owner}/{name}/runs",
            get(|Path((owner, name)): Path<(String, String)>| async move {
                assert_eq!((owner.as_str(), name.as_str()), ("team/tools", "quiet"));
                Json(json!([{"id":"older", "status":"succeeded"}, {"id":"oldest","status":"failed"}]))
            }),
        );
        let plugin = CastPlugin::new(CastPluginConfig {
            url: spawn_router(upstream).await,
            ..Default::default()
        });
        let mut ov = CastOverview {
            repos: ["busy", "quiet"]
                .map(|name| parse_repo_summary(json!({"owner":"team/tools", "name":name})))
                .to_vec(),
            runs: vec![
                RunSummary {
                    repo: "team/tools/busy".to_owned(),
                    ..Default::default()
                };
                100
            ],
            ..Default::default()
        };
        plugin.backend().fill_missing_latest(&mut ov).await;
        assert_eq!(ov.runs.len(), 101);
        assert_eq!(ov.runs[100].repo, "team/tools/quiet");
        assert_eq!(ov.runs[100].id, "older");
    }

    #[test]
    fn nested_cast_routes_validate_each_component() {
        let full = validate_repo_parts("user/team/lib", "core").unwrap();
        assert_eq!(encoded_repo(&full).unwrap(), "user%2Fteam%2Flib/core");
        for owner in ["user//team", "/team", "team/", "team/../other", "team/%2F"] {
            assert!(validate_repo_parts(owner, "core").is_err());
        }
        assert!(validate_repo_parts("user", "lib/core").is_err());
    }

    #[test]
    fn normalizes_statuses_and_unwraps_run_detail_with_warnings() {
        assert_eq!(normalize_status("pending"), "queued");
        assert_eq!(normalize_status("uploading"), "publishing");
        assert_eq!(normalize_status("canceled"), "cancelled");
        assert_eq!(normalize_status("building"), "building");
        assert_eq!(normalize_status("unknown_future"), "skipped");

        let detail = parse_run_detail(
            json!({
                "run": {
                    "id": "run-42",
                    "repo_id": "repo-1",
                    "branch": "main",
                    "commit": "abcdef1234",
                    "status": "uploading"
                },
                "jobs": [
                    {
                        "id": "job-1",
                        "run_id": "run-42",
                        "attr": "packages.x86_64-linux.a",
                        "system": "x86_64-linux",
                        "status": "cached",
                        "warnings": ["retrying build", {"level": "warning", "message": "retrying build", "count": 2}]
                    }
                ]
            }),
            None,
        );
        assert_eq!(detail.run.id, "run-42");
        assert_eq!(detail.run.status, "publishing");
        assert_eq!(detail.jobs.len(), 1);
        assert_eq!(detail.jobs[0].status, "succeeded");
        assert!(detail.jobs[0].cached);
        assert_eq!(detail.eval_warnings.len(), 1);
        assert_eq!(detail.eval_warnings[0].message, "retrying build");
        assert_eq!(detail.eval_warnings[0].count, 3);
    }

    #[tokio::test]
    async fn enforces_visibility_logs_artifacts_and_admin_mutations() {
        let upstream = Router::new()
            .route(
                "/api/v1/repos",
                get(|| async {
                    Json(json!([
                        {"id": "pub1", "owner": "open/team/lib", "name": "demo", "enabled": true, "private": false},
                        {"id": "priv1", "owner": "sec", "name": "vault", "enabled": true, "private": true}
                    ]))
                }),
            )
            .route(
                "/api/v1/runs",
                get(|| async {
                    Json(json!([
                        {"id": "r-pub", "repo_id": "pub1", "branch": "main", "status": "running"},
                        {"id": "r-priv", "repo_id": "priv1", "branch": "main", "status": "queued"}
                    ]))
                }),
            )
            .route(
                "/api/v1/repos/{owner}/{name}/runs",
                get(|Path((owner, name)): Path<(String, String)>| async move {
                    assert_eq!(owner, "open/team/lib");
                    assert_eq!(name, "demo");
                    Json(json!([{"id": "r-pub", "repo_id": "pub1", "status": "running"}]))
                }),
            )
            .route(
                "/api/v1/runs/r-pub",
                get(|| async {
                    Json(json!({
                        "run": {"id": "r-pub", "repo_id": "pub1", "branch": "main", "status": "running"},
                        "jobs": [{"id": "j-pub", "run_id": "r-pub", "attr": "checks.x86_64-linux.ok", "system": "x86_64-linux", "status": "building"}]
                    }))
                }),
            )
            .route(
                "/api/v1/runs/r-priv",
                get(|| async {
                    Json(json!({
                        "run": {"id": "r-priv", "repo_id": "priv1", "branch": "main", "status": "succeeded"},
                        "jobs": [{"id": "j-priv", "run_id": "r-priv", "attr": "checks.x86_64-linux.sec", "system": "x86_64-linux", "status": "succeeded"}]
                    }))
                }),
            )
            .route("/api/v1/runs/r-pub/jobs", get(|| async { Json(json!([])) }))
            .route("/api/v1/runs/r-priv/jobs", get(|| async { Json(json!([])) }))
            .route("/api/v1/jobs/j-pub/log", get(|| async { "public log line\n" }))
            .route("/api/v1/jobs/j-priv/log", get(|| async { "secret log line\n" }))
            .route(
                "/api/v1/jobs/j-pub/artifacts/out.txt",
                get(|| async { "artifact-bytes" }),
            )
            .route(
                "/api/v1/jobs/j-priv/artifacts/secret.txt",
                get(|| async { "secret-bytes" }),
            )
            .route(
                "/api/v1/runs/r-pub/priority",
                post(|| async { Json(json!({"id": "r-pub", "priority": 20})) }),
            )
            .route(
                "/readyz",
                get(|| async { Json(json!({"status": "ok", "version": "0.2.0"})) }),
            );
        let upstream_url = spawn_router(upstream).await;

        let tmp = std::env::temp_dir().join(format!("cast-test-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let plugin = CastPlugin::new(CastPluginConfig {
            url: upstream_url,
            secrets_dir: Some(tmp.clone()),
            ..Default::default()
        });
        let host = Arc::new(BffHost {
            app_id: "cast".to_owned(),
            mode_is_fixture: false,
            http: reqwest::Client::new(),
            cache: BffCache::new(Duration::from_secs(1), 64),
            auth: Arc::new(TestAuth),
        });
        let app = plugin.router(host).unwrap();
        let bff_url = spawn_router(app).await;
        let client = reqwest::Client::new();

        // Anonymous overview hides private repo & run.
        let anon_ov: CastOverview = client
            .get(format!("{bff_url}/bff/v1/cast/overview"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(anon_ov.repos.len(), 1);
        assert_eq!(anon_ov.repos[0].full_name, "open/team/lib/demo");
        assert_eq!(anon_ov.runs.len(), 1);

        let queues: QueuesState = client
            .get(format!("{bff_url}/bff/v1/cast/queues"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(queues.active_runs.len(), 1);
        let detail = &queues.active_runs[0].detail;
        assert_eq!(detail.run.repo, "open/team/lib/demo");
        assert_eq!(detail.jobs[0].id, "j-pub");
        let path = encoded_repo(&detail.run.repo).unwrap();
        let history: Vec<RunSummary> = client
            .get(format!("{bff_url}/bff/v1/cast/repos/{path}/runs"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(history[0].repo, detail.run.repo);

        // Signed-in non-admin sees private repo & private logs.
        let user_ov: CastOverview = client
            .get(format!("{bff_url}/bff/v1/cast/overview"))
            .header("x-user", "alice")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(user_ov.repos.len(), 2);

        let anon_priv_log = client
            .get(format!("{bff_url}/bff/v1/cast/jobs/j-priv/log"))
            .send()
            .await
            .unwrap();
        assert_eq!(anon_priv_log.status(), StatusCode::FORBIDDEN);

        let user_priv_log = client
            .get(format!("{bff_url}/bff/v1/cast/jobs/j-priv/log"))
            .header("x-user", "alice")
            .send()
            .await
            .unwrap();
        assert_eq!(user_priv_log.status(), StatusCode::OK);
        assert!(user_priv_log.text().await.unwrap().contains("secret log"));

        // Public artifact proxy works for anonymous, private artifact blocked for anonymous.
        let pub_art = client
            .get(format!(
                "{bff_url}/bff/v1/cast/jobs/j-pub/artifacts/out.txt"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(pub_art.status(), StatusCode::OK);
        assert_eq!(pub_art.text().await.unwrap(), "artifact-bytes");

        let priv_art = client
            .get(format!(
                "{bff_url}/bff/v1/cast/jobs/j-priv/artifacts/secret.txt"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(priv_art.status(), StatusCode::FORBIDDEN);

        // Non-admin mutation rejected; build_admin allowed.
        let user_prio = client
            .post(format!("{bff_url}/bff/v1/cast/runs/r-pub/priority"))
            .header("x-user", "alice")
            .json(&json!({"priority": 20}))
            .send()
            .await
            .unwrap();
        assert_eq!(user_prio.status(), StatusCode::FORBIDDEN);

        let admin_prio = client
            .post(format!("{bff_url}/bff/v1/cast/runs/r-pub/priority"))
            .header("x-user", "bob")
            .header("x-roles", "build_admin")
            .json(&json!({"priority": 20}))
            .send()
            .await
            .unwrap();
        assert_eq!(admin_prio.status(), StatusCode::OK);

        // Daemon secrets CRUD.
        let put_sec = client
            .put(format!("{bff_url}/bff/v1/cast/daemon-secrets"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .json(&json!({"values": {"bank-token": "tok-abc"}}))
            .send()
            .await
            .unwrap();
        assert_eq!(put_sec.status(), StatusCode::OK);

        let list_sec: Vec<DaemonSecretStatus> = client
            .get(format!("{bff_url}/bff/v1/cast/daemon-secrets"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(list_sec.iter().any(|s| s.name == "bank-token" && s.saved));

        let _ = client
            .delete(format!("{bff_url}/bff/v1/cast/daemon-secrets/bank-token"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap();
        let list_after: Vec<DaemonSecretStatus> = client
            .get(format!("{bff_url}/bff/v1/cast/daemon-secrets"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            list_after
                .iter()
                .any(|s| s.name == "bank-token" && !s.saved)
        );

        let _ = std::fs::remove_dir_all(&tmp);
        let _ = Request::builder().uri("/");
    }

    #[test]
    fn preserves_interrupted_unneeded_and_reused_from() {
        assert_eq!(normalize_status("interrupted"), "interrupted");
        assert_eq!(normalize_status("unneeded"), "unneeded");
        assert_eq!(normalize_status("reused"), "reused");

        let detail = parse_run_detail(
            json!({
                "run": {"id": "r1", "status": "succeeded"},
                "jobs": [
                    {
                        "id": "j1",
                        "run_id": "r1",
                        "attr": "checks.x86_64-linux.test",
                        "system": "x86_64-linux",
                        "status": "interrupted"
                    },
                    {
                        "id": "j2",
                        "run_id": "r1",
                        "attr": "packages.x86_64-linux.app",
                        "system": "x86_64-linux",
                        "status": "unneeded"
                    },
                    {
                        "id": "j3",
                        "run_id": "r1",
                        "attr": "packages.x86_64-linux.cached",
                        "system": "x86_64-linux",
                        "status": "succeeded",
                        "reused_from": {"run_id": "r0", "job_id": "j0", "log_id": "l0"}
                    }
                ]
            }),
            None,
        );
        assert_eq!(detail.jobs[0].status, "interrupted");
        assert_eq!(detail.jobs[1].status, "unneeded");
        assert_eq!(
            detail.jobs[2].reused_from,
            Some(ReusedFrom {
                run_id: Some("r0".to_owned()),
                job_id: Some("j0".to_owned()),
                log_id: Some("l0".to_owned()),
            })
        );
    }

    #[test]
    fn parses_prometheus_metrics() {
        let sample = r#"
# HELP cast_runs_total Total runs by status
# TYPE cast_runs_total counter
cast_runs_total{status="succeeded"} 42
cast_runs_total{status="failed"} 3
cast_jobs_total{status="succeeded"} 120
cast_jobs_total{status="cached"} 30
cast_publish_queue_pending 4
cast_s3_storage_configured 1
"#;
        let parsed = parse_prometheus_metrics(sample);
        assert!(parsed.available);
        assert_eq!(parsed.runs_total, 45);
        assert_eq!(parsed.runs_by_status.get("succeeded"), Some(&42));
        assert_eq!(parsed.runs_by_status.get("failed"), Some(&3));
        assert_eq!(parsed.jobs_total, 150);
        assert_eq!(parsed.publish_queue_pending, 4);
        assert!(parsed.s3_storage_configured);
    }

    #[tokio::test]
    async fn validates_job_secrets_and_hostkey_tofu_flow() {
        let captured_secret: Arc<RwLock<Option<serde_json::Value>>> = Arc::new(RwLock::new(None));
        let cap_sec_clone = Arc::clone(&captured_secret);
        let captured_builder: Arc<RwLock<Option<serde_json::Value>>> = Arc::new(RwLock::new(None));
        let cap_bld_clone = Arc::clone(&captured_builder);

        let upstream = Router::new()
            .route(
                "/api/v1/secrets/DEPLOY_TOKEN",
                put(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_sec_clone);
                    async move {
                        *cap.write().unwrap() = Some(body);
                        Json(json!({"ok": true}))
                    }
                }),
            )
            .route(
                "/api/v1/secrets",
                get(|| async {
                    Json(json!([
                        {
                            "name": "DEPLOY_TOKEN",
                            "refs": ["main", "v*"],
                            "created_at": "2026-01-01T00:00:00Z"
                        }
                    ]))
                }),
            )
            .route(
                "/api/v1/builders/worker-1/hostkey",
                post(|| async {
                    Json(json!({
                        "candidate": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestCandidateKey1234567890",
                        "saved": false
                    }))
                }),
            )
            .route(
                "/api/v1/builders",
                get(|| async {
                    Json(json!([
                        {
                            "id": "b1",
                            "name": "worker-1",
                            "address": "10.0.0.5",
                            "user": "cast-worker",
                            "jobs": 4,
                            "speed": 1,
                            "enabled": true,
                            "host_key": ""
                        }
                    ]))
                })
                .post(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_bld_clone);
                    async move {
                        *cap.write().unwrap() = Some(body);
                        Json(json!({"ok": true}))
                    }
                }),
            )
            .route("/api/v1/systems", get(|| async { Json(json!([])) }))
            .route(
                "/api/v1/builders/worker-1/capabilities",
                get(|| async { Json(json!([])) }),
            );
        let upstream_url = spawn_router(upstream).await;

        let plugin = CastPlugin::new(CastPluginConfig {
            url: upstream_url,
            ..Default::default()
        });
        let host = Arc::new(BffHost {
            app_id: "cast".to_owned(),
            mode_is_fixture: false,
            http: reqwest::Client::new(),
            cache: BffCache::new(Duration::from_secs(1), 64),
            auth: Arc::new(TestAuth),
        });
        let app = plugin.router(host).unwrap();
        let bff_url = spawn_router(app).await;
        let client = reqwest::Client::new();

        // Lowercase secret name rejected.
        let bad_name = client
            .put(format!("{bff_url}/bff/v1/cast/secrets"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .json(&json!({"name": "lower_key", "value": "secret", "refs": ["main"]}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_name.status(), StatusCode::BAD_REQUEST);

        // Empty refs rejected.
        let bad_refs = client
            .put(format!("{bff_url}/bff/v1/cast/secrets"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .json(&json!({"name": "DEPLOY_TOKEN", "value": "secret", "refs": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_refs.status(), StatusCode::BAD_REQUEST);

        // Valid uppercase name + refs succeeds and forwards {"value", "refs"}.
        let ok_sec = client
            .put(format!("{bff_url}/bff/v1/cast/secrets"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .json(&json!({"name": "DEPLOY_TOKEN", "value": "s3cr3t", "refs": ["main", "v*"]}))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_sec.status(), StatusCode::OK);
        let sent = captured_secret.read().unwrap().clone().unwrap();
        assert_eq!(sent["value"], "s3cr3t");
        assert_eq!(sent["refs"], json!(["main", "v*"]));

        // Listing secrets preserves refs + created_at.
        let listed: Vec<SecretStatus> = client
            .get(format!("{bff_url}/bff/v1/cast/secrets"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].refs, vec!["main", "v*"]);
        assert_eq!(
            listed[0].created_at.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );

        // Hostkey TOFU flow: fetch returns candidate with saved=false and does not claim saved.
        let hk: HostkeyCandidateResult = client
            .post(format!("{bff_url}/bff/v1/cast/builders/worker-1/hostkey"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!hk.saved);
        assert!(hk.candidate.starts_with("ssh-ed25519 "));
        assert!(hk.message.contains("not saved"));

        // Trust & save via PUT /bff/v1/cast/builders/{name}.
        let trust_resp = client
            .put(format!("{bff_url}/bff/v1/cast/builders/worker-1"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .json(&json!({
                "name": "worker-1",
                "address": "10.0.0.5",
                "user": "cast-worker",
                "jobs": 4,
                "speed": 1,
                "features": [],
                "systems": [],
                "host_key": hk.candidate,
                "enabled": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(trust_resp.status(), StatusCode::OK);
        let saved_bld = captured_builder.read().unwrap().clone().unwrap();
        assert_eq!(saved_bld["host_key"], hk.candidate);
    }
}

//! Cast BFF plugin: pooled HTTP client, SSE log proxy, artifact proxy, rules, queues, builders & secrets.

use crate::protocol::{
    AddRepoReq, ArtifactItem, AttemptObservation, BuilderCacheStats, BuilderInput,
    BuilderInspectResult, BuilderInventory, BuilderPolicy, BuilderProfile, BuilderSummary,
    BuildersState, CapabilityRecord, CastAnalytics, CastMetrics, CastOverview, CastTokenItem,
    CastWebhookItem, CheckResultEntry, CreateCastTokenReq, CreateCastWebhookReq, CreatedCastToken,
    DAEMON_SECRET_FIELDS, DEFAULT_SYSTEMS, DaemonSecretStatus, DispatchRunReq, EvalWarning,
    FeedEvent, FlakeInputNode, FlakeInputsSnapshot, GcReport, GcReq, HostkeyCandidateResult,
    JobAttempt, JobDetail, JobPublication, LogSearchResponse, LogStreamEvent, ManifestInputLock,
    ManifestJobEntry, PatchSecretReq, PinClaim, ProbeBuilderReq, ProvenanceList, ProvenanceRecord,
    ProvenanceVerifyReq, ProvenanceVerifyResult, PublicationEntry, PublicationsPage,
    PutDaemonSecretsReq, PutSecretReq, QueueBuilderStatus, QueueRunEntry, QueuesState,
    RepoOutputItem, RepoOutputsPage, RepoRefItem, RepoRefsPage, RepoRulesCache, RepoRulesConfig,
    RepoRulesTrigger, RepoSettingsPayload, RepoSummary, RestartRunReq, RetryFailedPublicationsReq,
    ReusedFrom, RunCompareResult, RunDetail, RunManifest, RunSummary, RunTrigger, ScheduleEntry,
    SecretStatus, SetRepoCachesReq, SetRunPriorityReq, SetSystemReq, SystemAssignment,
    TransferPinReq, TriggerRefReq, TriggerRepoReq, TriggerRunReq, UpdateCastWebhookReq,
    UpdateRepoReq, WebhookDeliveriesPage, WebhookDeliveryItem, is_active_status, is_valid_address,
    is_valid_branch, is_valid_builder_name, is_valid_features, is_valid_git_url, is_valid_host_key,
    is_valid_identifier, is_valid_secret_name, is_valid_system, normalize_status,
    parse_repo_owner_name_from_url,
};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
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
            .route("/bff/v1/cast/schedules", get(cast_global_schedules))
            .route(
                "/bff/v1/cast/analytics/overview",
                get(cast_analytics_overview),
            )
            .route(
                "/bff/v1/cast/analytics/repos/{owner}/{name}",
                get(cast_analytics_repo),
            )
            .route(
                "/bff/v1/cast/analytics/repos/{owner}/{name}/{*rest}",
                get(cast_analytics_nested_repo),
            )
            .route(
                "/bff/v1/cast/tokens",
                get(cast_list_tokens).post(cast_create_token),
            )
            .route("/bff/v1/cast/tokens/{jti}", delete(cast_revoke_token))
            .route("/bff/v1/cast/gc", post(cast_run_gc))
            .route(
                "/bff/v1/cast/webhooks",
                get(cast_list_webhooks).post(cast_create_webhook),
            )
            .route(
                "/bff/v1/cast/webhooks/{id}",
                get(cast_get_webhook)
                    .patch(cast_update_webhook)
                    .delete(cast_delete_webhook),
            )
            .route(
                "/bff/v1/cast/webhooks/{id}/deliveries",
                get(cast_webhook_deliveries),
            )
            .route(
                "/bff/v1/cast/webhooks/{id}/deliveries/{delivery_id}/replay",
                post(cast_replay_webhook_delivery),
            )
            .route("/bff/v1/cast/webhooks/{id}/test", post(cast_test_webhook))
            .route("/bff/v1/cast/feed/stream", get(cast_feed_stream))
            .route("/bff/v1/cast/metrics", get(cast_metrics))
            .route("/bff/v1/cast/repos", post(cast_add_repo))
            .route(
                "/bff/v1/cast/repos/{owner}/{name}",
                patch(cast_update_repo).delete(cast_remove_repo),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/runs",
                get(cast_repo_runs),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/trigger",
                post(cast_trigger_repo),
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
                "/bff/v1/cast/repos/{owner}/{name}/refs",
                get(cast_repo_refs),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/flake-inputs",
                get(cast_repo_flake_inputs),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/outputs",
                get(cast_repo_outputs),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/schedules",
                get(cast_repo_schedules),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/schedules/{schedule}/pause",
                post(cast_pause_schedule),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/schedules/{schedule}/resume",
                post(cast_resume_schedule),
            )
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/schedules/{schedule}/fire",
                post(cast_fire_schedule),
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
            .route(
                "/bff/v1/cast/repos/{owner}/{name}/{*rest}",
                get(cast_nested_repo_get)
                    .post(cast_nested_repo_post)
                    .put(cast_nested_repo_put)
                    .patch(cast_nested_repo_patch)
                    .delete(cast_nested_repo_delete),
            )
            .route("/bff/v1/cast/badge/{owner}/{name}", get(cast_repo_badge))
            .route(
                "/bff/v1/cast/badge/{owner}/{name}/{*rest}",
                get(cast_nested_repo_badge),
            )
            .route("/bff/v1/cast/runs/trigger", post(cast_trigger_run))
            .route("/bff/v1/cast/runs/cancel-all", post(cast_cancel_all_runs))
            .route("/bff/v1/cast/runs/compare", get(cast_compare_runs))
            .route(
                "/bff/v1/cast/runs/{id}",
                get(cast_run_detail).delete(cast_delete_run),
            )
            .route("/bff/v1/cast/runs/{id}/manifests", get(cast_run_manifests))
            .route(
                "/bff/v1/cast/runs/{id}/flake-inputs",
                get(cast_run_flake_inputs),
            )
            .route(
                "/bff/v1/cast/runs/{id}/provenance",
                get(cast_run_provenance),
            )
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
            .route("/bff/v1/cast/jobs/{id}", get(cast_job_detail))
            .route("/bff/v1/cast/jobs/{id}/restart", post(cast_restart_job))
            .route("/bff/v1/cast/jobs/{id}/cancel", post(cast_cancel_job))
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
                "/bff/v1/cast/jobs/{id}/provenance",
                get(cast_job_provenance),
            )
            .route(
                "/bff/v1/cast/provenance/verify",
                post(cast_verify_provenance),
            )
            .route(
                "/bff/v1/cast/attempts/{id}/observations",
                get(cast_attempt_observations),
            )
            .route("/bff/v1/cast/publications", get(cast_list_publications))
            .route(
                "/bff/v1/cast/publications/retry-failed",
                post(cast_retry_failed_publications),
            )
            .route(
                "/bff/v1/cast/publications/cancel-failed",
                post(cast_cancel_failed_publications),
            )
            .route(
                "/bff/v1/cast/publications/{id}/retry",
                post(cast_retry_publication),
            )
            .route(
                "/bff/v1/cast/publications/{id}/override",
                post(cast_override_publication),
            )
            .route(
                "/bff/v1/cast/publications/{id}/cancel",
                post(cast_cancel_publication),
            )
            .route(
                "/bff/v1/cast/builders",
                get(cast_builders).post(cast_save_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}",
                put(cast_update_builder)
                    .patch(cast_update_builder)
                    .delete(cast_delete_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/drain",
                post(cast_drain_builder),
            )
            .route(
                "/bff/v1/cast/builders/{name}/undrain",
                post(cast_undrain_builder),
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
            .route(
                "/bff/v1/cast/systems/{system}",
                put(cast_set_system).delete(cast_delete_system),
            )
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
            .route(
                "/bff/v1/cast/secrets/{name}",
                patch(cast_patch_secret).delete(cast_delete_secret),
            )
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

async fn ensure_run_id_visible(
    state: &CastRouteState,
    headers: &HeaderMap,
    run_id: &str,
) -> BffResult<()> {
    if state.host.identity(headers).signed_in() {
        return Ok(());
    }
    let ov = state.backend.overview().await?;
    if let Some(run) = ov.runs.iter().find(|r| r.id == run_id) {
        let repo = ov
            .repos
            .iter()
            .find(|r| r.full_name == run.repo || (!run.repo_id.is_empty() && r.id == run.repo_id));
        return match repo {
            Some(r) if !r.private => Ok(()),
            _ => Err(BffError::forbidden(
                "sign in to view this private repository",
            )),
        };
    }
    let run = state.backend.get_run_summary(run_id).await?;
    let repo = ov
        .repos
        .iter()
        .find(|r| r.full_name == run.repo || (!run.repo_id.is_empty() && r.id == run.repo_id));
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
    let job = state.backend.job_detail(job_id).await?;
    if job.run_id.is_empty() {
        return Err(BffError::forbidden(
            "sign in to view this private repository",
        ));
    }
    ensure_run_id_visible(state, headers, &job.run_id).await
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

fn split_nested_repo_parts(owner: &str, name: &str, rest: &str) -> BffResult<String> {
    let trimmed = rest.trim_matches('/');
    let full = if trimmed.is_empty() {
        format!("{owner}/{name}")
    } else {
        format!("{owner}/{name}/{trimmed}")
    };
    let (repo_owner, repo_name) = full
        .rsplit_once('/')
        .ok_or_else(|| BffError::bad_request("invalid repository path"))?;
    validate_repo_parts(repo_owner, repo_name)
}

fn parse_optional_json_body<T: Default + serde::de::DeserializeOwned>(
    bytes: &[u8],
) -> BffResult<T> {
    let trimmed: Vec<u8> = bytes
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace())
        .collect();
    if trimmed.is_empty() || trimmed == b"null" {
        return Ok(T::default());
    }
    serde_json::from_slice(&trimmed)
        .map_err(|e| BffError::bad_request(format!("invalid request body: {e}")))
}

fn parse_uri_query<T: serde::de::DeserializeOwned>(uri: &Uri) -> BffResult<T> {
    Query::<T>::try_from_uri(uri)
        .map(|Query(v)| v)
        .map_err(|e| BffError::bad_request(format!("invalid query parameters: {e}")))
}

#[derive(Default, Deserialize)]
struct BranchOptQuery {
    #[serde(default)]
    branch: Option<String>,
}

#[derive(Default, Deserialize)]
struct NarFormatQuery {
    #[serde(default)]
    format: Option<String>,
}

#[derive(Default, Deserialize)]
struct RefsListQuery {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
}

#[derive(Default, Deserialize)]
struct RefOptQuery {
    #[serde(rename = "ref", default)]
    r#ref: Option<String>,
}

#[derive(Default, Deserialize)]
struct OutputsListQuery {
    #[serde(rename = "ref", default)]
    r#ref: Option<String>,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    system: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
}

#[derive(Default, Deserialize)]
struct CompareRunsQuery {
    from: String,
    to: String,
}

#[derive(Default, Deserialize)]
struct ObservationListQuery {
    #[serde(default)]
    job_id: Option<String>,
    #[serde(default)]
    after: Option<i64>,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Default, Deserialize)]
struct LogProxyQuery {
    #[serde(default)]
    tail: Option<usize>,
    #[serde(default)]
    head: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    timestamps: Option<bool>,
    #[serde(default)]
    download: Option<String>,
}

impl LogProxyQuery {
    fn wants_download(&self) -> bool {
        self.download
            .as_deref()
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
    }
}

#[derive(Default, Deserialize)]
struct PublicationsListQuery {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
}

#[derive(Default, Deserialize)]
struct AnalyticsDaysQuery {
    #[serde(default)]
    days: Option<u64>,
}

#[derive(Default, Deserialize)]
struct PaginationQuery {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
}

#[derive(Default, Deserialize)]
struct TriggerRunBody {
    repo: String,
    #[serde(rename = "ref", default)]
    r#ref: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    attributes: Vec<String>,
    #[serde(default)]
    inputs: BTreeMap<String, String>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(default)]
    force_rebuild: bool,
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
    cast_repo_runs_inner(&state, &headers, &full, q).await
}

async fn cast_repo_runs_inner(
    state: &CastRouteState,
    headers: &HeaderMap,
    full: &str,
    q: BranchOptQuery,
) -> BffResult<Json<Vec<RunSummary>>> {
    ensure_repo_visible(state, headers, full).await?;
    let branch = q.branch.as_deref().map(str::trim).filter(|b| !b.is_empty());
    if let Some(b) = branch
        && !is_valid_branch(b)
    {
        return Err(BffError::bad_request("invalid branch name"));
    }
    Ok(Json(state.backend.repo_runs(full, branch).await?))
}

async fn cast_trigger_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    body: Bytes,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    let req: TriggerRepoReq = parse_optional_json_body(&body)?;
    Ok(Json(state.backend.trigger_repo(&full, &req).await?))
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

async fn cast_repo_refs(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Query(q): Query<RefsListQuery>,
) -> BffResult<Json<RepoRefsPage>> {
    let full = validate_repo_parts(&owner, &name)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    Ok(Json(state.backend.repo_refs(&full, &q).await?))
}

async fn cast_repo_flake_inputs(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Query(q): Query<RefOptQuery>,
) -> BffResult<Json<FlakeInputsSnapshot>> {
    let full = validate_repo_parts(&owner, &name)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    Ok(Json(
        state
            .backend
            .repo_flake_inputs(&full, q.r#ref.as_deref())
            .await?,
    ))
}

async fn cast_repo_outputs(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Query(q): Query<OutputsListQuery>,
) -> BffResult<Json<RepoOutputsPage>> {
    let full = validate_repo_parts(&owner, &name)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    Ok(Json(state.backend.repo_outputs(&full, &q).await?))
}

async fn cast_repo_schedules(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
) -> BffResult<Json<Vec<ScheduleEntry>>> {
    let full = validate_repo_parts(&owner, &name)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    Ok(Json(state.backend.repo_schedules(&full).await?))
}

async fn cast_global_schedules(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Query(q): Query<RepoOptQuery>,
) -> BffResult<Json<Vec<ScheduleEntry>>> {
    let signed_in = state.host.identity(&headers).signed_in();
    let mut items = state.backend.global_schedules(q.repo.as_deref()).await?;
    if !signed_in && let Ok(ov) = state.backend.overview().await {
        let public_repos: BTreeSet<String> = ov
            .repos
            .into_iter()
            .filter(|r| !r.private)
            .map(|r| r.full_name)
            .collect();
        items.retain(|s| public_repos.contains(&s.repo));
    }
    Ok(Json(items))
}

async fn cast_pause_schedule(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, schedule)): Path<(String, String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(
        state
            .backend
            .schedule_action(&full, &schedule, "pause")
            .await?,
    ))
}

async fn cast_resume_schedule(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, schedule)): Path<(String, String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(
        state
            .backend
            .schedule_action(&full, &schedule, "resume")
            .await?,
    ))
}

async fn cast_fire_schedule(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, schedule)): Path<(String, String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(
        state
            .backend
            .schedule_action(&full, &schedule, "fire")
            .await?,
    ))
}

async fn cast_nested_repo_get(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, rest)): Path<(String, String, String)>,
    uri: Uri,
) -> BffResult<Response> {
    let trimmed = rest.trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/runs") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        let q: BranchOptQuery = parse_uri_query(&uri)?;
        return Ok(cast_repo_runs_inner(&state, &headers, &full, q)
            .await?
            .into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/rules") {
        let _ = state.host.require_admin(&headers, "cast")?;
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        return Ok(Json(state.backend.get_repo_rules(&full).await?).into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/caches") {
        let _ = state.host.require_admin(&headers, "cast")?;
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        return Ok(Json(state.backend.get_repo_caches(&full).await?).into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/refs") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        ensure_repo_visible(&state, &headers, &full).await?;
        let q: RefsListQuery = parse_uri_query(&uri)?;
        return Ok(Json(state.backend.repo_refs(&full, &q).await?).into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/flake-inputs") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        ensure_repo_visible(&state, &headers, &full).await?;
        let q: RefOptQuery = parse_uri_query(&uri)?;
        return Ok(Json(
            state
                .backend
                .repo_flake_inputs(&full, q.r#ref.as_deref())
                .await?,
        )
        .into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/outputs") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        ensure_repo_visible(&state, &headers, &full).await?;
        let q: OutputsListQuery = parse_uri_query(&uri)?;
        return Ok(Json(state.backend.repo_outputs(&full, &q).await?).into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/schedules") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        ensure_repo_visible(&state, &headers, &full).await?;
        return Ok(Json(state.backend.repo_schedules(&full).await?).into_response());
    }
    Err(BffError::not_found("unknown repository endpoint"))
}

async fn cast_nested_repo_post(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, rest)): Path<(String, String, String)>,
    body: Bytes,
) -> BffResult<Response> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let trimmed = rest.trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/dispatch") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        let req: DispatchRunReq = parse_optional_json_body(&body)?;
        return Ok(Json(state.backend.dispatch_run(&full, &req).await?).into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/trigger") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        let req: TriggerRepoReq = parse_optional_json_body(&body)?;
        return Ok(Json(state.backend.trigger_repo(&full, &req).await?).into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/triggers") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        let req: TriggerRefReq = serde_json::from_slice(&body)
            .map_err(|e| BffError::bad_request(format!("invalid trigger body: {e}")))?;
        return Ok(Json(state.backend.trigger_ref(&full, &req).await?).into_response());
    }
    for (suffix, action) in [
        ("/pause", "pause"),
        ("/resume", "resume"),
        ("/fire", "fire"),
    ] {
        if let Some(before) = trimmed.strip_suffix(suffix)
            && let Some((prefix, sched)) = before.rsplit_once("/schedules/")
            && !sched.is_empty()
            && !sched.contains('/')
        {
            let full = split_nested_repo_parts(&owner, &name, prefix)?;
            return Ok(
                Json(state.backend.schedule_action(&full, sched, action).await?).into_response(),
            );
        }
    }
    Err(BffError::not_found("unknown repository endpoint"))
}

async fn cast_nested_repo_put(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, rest)): Path<(String, String, String)>,
    body: Bytes,
) -> BffResult<Response> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let trimmed = rest.trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/rules") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        let req: RepoRulesConfig = serde_json::from_slice(&body)
            .map_err(|e| BffError::bad_request(format!("invalid rules body: {e}")))?;
        return Ok(Json(state.backend.save_repo_rules(&full, &req).await?).into_response());
    }
    if let Some(prefix) = trimmed.strip_suffix("/caches") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        let req: SetRepoCachesReq = serde_json::from_slice(&body)
            .map_err(|e| BffError::bad_request(format!("invalid caches body: {e}")))?;
        return Ok(Json(state.backend.set_repo_caches(&full, &req.caches).await?).into_response());
    }
    Err(BffError::not_found("unknown repository endpoint"))
}

async fn cast_nested_repo_patch(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, rest)): Path<(String, String, String)>,
    body: Bytes,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = split_nested_repo_parts(&owner, &name, &rest)?;
    let req: UpdateRepoReq = serde_json::from_slice(&body)
        .map_err(|e| BffError::bad_request(format!("invalid repo update body: {e}")))?;
    Ok(Json(state.backend.update_repo(&full, &req).await?))
}

async fn cast_nested_repo_delete(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, rest)): Path<(String, String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let trimmed = rest.trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/caches") {
        let full = split_nested_repo_parts(&owner, &name, prefix)?;
        return Ok(Json(state.backend.clear_repo_caches(&full).await?));
    }
    let full = split_nested_repo_parts(&owner, &name, trimmed)?;
    Ok(Json(state.backend.remove_repo(&full).await?))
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

async fn cast_nested_repo_badge(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, rest)): Path<(String, String, String)>,
    Query(q): Query<BranchOptQuery>,
) -> BffResult<Response> {
    let trimmed = rest.trim_matches('/');
    let clean_rest = trimmed.strip_suffix(".svg").unwrap_or(trimmed);
    let full = split_nested_repo_parts(&owner, &name, clean_rest)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    let (repo_owner, repo_name) = full
        .rsplit_once('/')
        .ok_or_else(|| BffError::bad_request("invalid repository path"))?;
    let branch = q.branch.as_deref().map(str::trim).filter(|b| !b.is_empty());
    state
        .backend
        .proxy_badge(repo_owner, repo_name, branch)
        .await
}

#[derive(Default, Deserialize)]
struct OverviewQuery {
    #[serde(default)]
    fresh: Option<String>,
}

async fn cast_overview(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Query(q): Query<OverviewQuery>,
) -> BffResult<Json<CastOverview>> {
    let signed_in = state.host.identity(&headers).signed_in();
    let fresh = q
        .fresh
        .as_deref()
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"));
    let mut ov = if fresh {
        state.backend.overview_fresh().await?
    } else {
        state.backend.overview().await?
    };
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
    Ok(Json(state.backend.queues(signed_in).await?))
}

async fn cast_add_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.add_repo(&req).await?))
}

async fn cast_update_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Json(req): Json<UpdateRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let full = validate_repo_parts(&owner, &name)?;
    Ok(Json(state.backend.update_repo(&full, &req).await?))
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

async fn cast_delete_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    Ok(Json(state.backend.delete_run(&id).await?))
}

async fn cast_compare_runs(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Query(q): Query<CompareRunsQuery>,
) -> BffResult<Json<RunCompareResult>> {
    if !is_valid_identifier(&q.from) || !is_valid_identifier(&q.to) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    ensure_run_id_visible(&state, &headers, &q.from).await?;
    ensure_run_id_visible(&state, &headers, &q.to).await?;
    Ok(Json(state.backend.compare_runs(&q.from, &q.to).await?))
}

async fn cast_run_flake_inputs(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<FlakeInputsSnapshot>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    ensure_run_id_visible(&state, &headers, &id).await?;
    Ok(Json(state.backend.run_flake_inputs(&id).await?))
}

async fn cast_run_provenance(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ProvenanceList>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    ensure_run_id_visible(&state, &headers, &id).await?;
    Ok(Json(state.backend.run_provenance(&id).await?))
}

async fn cast_trigger_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<TriggerRunBody>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let opts = TriggerRepoReq {
        r#ref: req.r#ref,
        branch: req.branch,
        tag: req.tag,
        commit: req.commit,
        attributes: req.attributes,
        inputs: req.inputs,
        priority: req.priority,
        force_rebuild: req.force_rebuild,
    };
    Ok(Json(state.backend.trigger_repo(&req.repo, &opts).await?))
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
    Query(q): Query<RepoOptQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(
        state
            .backend
            .cancel_all_runs_scoped(q.repo.as_deref())
            .await?,
    ))
}

async fn cast_restart_run(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    let req: RestartRunReq = parse_optional_json_body(&body)?;
    Ok(Json(
        state.backend.restart_run_with_options(&id, &req).await?,
    ))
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

async fn cast_job_detail(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<JobDetail>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    let job = state.backend.job_detail(&id).await?;
    ensure_run_id_visible(&state, &headers, &job.run_id).await?;
    Ok(Json(job))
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

async fn cast_cancel_job(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    Ok(Json(state.backend.cancel_job(&id).await?))
}

async fn cast_job_provenance(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ProvenanceList>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    ensure_job_visible(&state, &headers, &id).await?;
    Ok(Json(state.backend.job_provenance(&id).await?))
}

async fn cast_verify_provenance(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<ProvenanceVerifyReq>,
) -> BffResult<Json<ProvenanceVerifyResult>> {
    if let Some(ref jid) = req.job_id {
        if !is_valid_identifier(jid) {
            return Err(BffError::bad_request("invalid job identifier"));
        }
        ensure_job_visible(&state, &headers, jid).await?;
    } else if !state.host.identity(&headers).signed_in() {
        return Err(BffError::forbidden("sign in to verify provenance directly"));
    }
    Ok(Json(state.backend.verify_provenance(&req).await?))
}

async fn cast_list_publications(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Query(q): Query<PublicationsListQuery>,
) -> BffResult<Json<PublicationsPage>> {
    let signed_in = state.host.identity(&headers).signed_in();
    let mut page = state.backend.list_publications(&q).await?;
    if !signed_in && let Ok(ov) = state.backend.overview().await {
        let public_repos: BTreeSet<String> = ov
            .repos
            .into_iter()
            .filter(|r| !r.private)
            .map(|r| r.full_name)
            .collect();
        page.items
            .retain(|p| p.repo.as_deref().is_some_and(|r| public_repos.contains(r)));
        page.total = page.items.len();
    }
    Ok(Json(page))
}

async fn cast_retry_failed_publications(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    body: Bytes,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let req: RetryFailedPublicationsReq = parse_optional_json_body(&body)?;
    Ok(Json(state.backend.retry_failed_publications(&req).await?))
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

async fn cast_override_publication(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid publication identifier"));
    }
    Ok(Json(state.backend.override_publication(&id).await?))
}

async fn cast_cancel_failed_publications(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    body: Bytes,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let req: RetryFailedPublicationsReq = parse_optional_json_body(&body)?;
    Ok(Json(state.backend.cancel_failed_publications(&req).await?))
}

async fn cast_cancel_publication(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid publication identifier"));
    }
    Ok(Json(state.backend.cancel_publication(&id).await?))
}

async fn cast_run_log(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<LogProxyQuery>,
) -> BffResult<Response> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid run identifier"));
    }
    ensure_run_id_visible(&state, &headers, &id).await?;
    state.backend.proxy_log("run", &id, &q).await
}

async fn cast_job_log(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<LogProxyQuery>,
) -> BffResult<Response> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid job identifier"));
    }
    ensure_job_visible(&state, &headers, &id).await?;
    state.backend.proxy_log("job", &id, &q).await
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
    ensure_run_id_visible(&state, &headers, &id).await?;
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
    ensure_run_id_visible(&state, &headers, &id).await?;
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
    Query(q): Query<ObservationListQuery>,
) -> BffResult<Json<Vec<AttemptObservation>>> {
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid attempt identifier"));
    }
    let signed_in = state.host.identity(&headers).signed_in();
    let use_auth = if signed_in {
        true
    } else if let Some(ref jid) = q.job_id {
        if !is_valid_identifier(jid) {
            return Err(BffError::bad_request("invalid job identifier"));
        }
        let job = state.backend.job_detail(jid).await?;
        ensure_run_id_visible(&state, &headers, &job.run_id).await?;
        let attempts = state.backend.job_attempts(jid).await?;
        if !attempts.iter().any(|a| a.id == id) {
            return Err(BffError::forbidden(
                "sign in to view observations for this attempt",
            ));
        }
        true
    } else {
        false
    };
    Ok(Json(
        state
            .backend
            .attempt_observations_paged(&id, q.after, q.limit, use_auth)
            .await?,
    ))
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
    Ok(Json(state.backend.update_builder(&req).await?))
}

async fn cast_drain_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(state.backend.set_builder_draining(&name, true).await?))
}

async fn cast_undrain_builder(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_builder_name(&name) {
        return Err(BffError::bad_request("names: a-z 0-9 -"));
    }
    Ok(Json(
        state.backend.set_builder_draining(&name, false).await?,
    ))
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

async fn cast_delete_system(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(system): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_system(&system) {
        return Err(BffError::bad_request("systems look like x86_64-linux"));
    }
    Ok(Json(state.backend.delete_system(&system).await?))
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
    Ok(Json(state.backend.list_daemon_secrets().await?))
}

async fn cast_save_daemon_secrets(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PutDaemonSecretsReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.save_daemon_secrets(&req.values).await?))
}

async fn cast_delete_daemon_secret(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.delete_daemon_secret(&name).await?))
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

async fn cast_patch_secret(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<PatchSecretReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.patch_secret(&name, &req).await?))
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

async fn cast_analytics_overview(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Query(q): Query<AnalyticsDaysQuery>,
) -> BffResult<Json<CastAnalytics>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    Ok(Json(state.backend.analytics_overview(q.days).await?))
}

async fn cast_analytics_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Query(q): Query<AnalyticsDaysQuery>,
) -> BffResult<Json<CastAnalytics>> {
    let full = validate_repo_parts(&owner, &name)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    Ok(Json(state.backend.analytics_repo(&full, q.days).await?))
}

async fn cast_analytics_nested_repo(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((owner, name, rest)): Path<(String, String, String)>,
    Query(q): Query<AnalyticsDaysQuery>,
) -> BffResult<Json<CastAnalytics>> {
    let full = split_nested_repo_parts(&owner, &name, &rest)?;
    ensure_repo_visible(&state, &headers, &full).await?;
    Ok(Json(state.backend.analytics_repo(&full, q.days).await?))
}

async fn cast_list_tokens(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<CastTokenItem>>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    Ok(Json(state.backend.list_tokens().await?))
}

async fn cast_create_token(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateCastTokenReq>,
) -> BffResult<Json<CreatedCastToken>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.create_token(&req).await?))
}

async fn cast_revoke_token(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(jti): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&jti) {
        return Err(BffError::bad_request("invalid token jti"));
    }
    Ok(Json(state.backend.revoke_token(&jti).await?))
}

async fn cast_run_gc(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    body: Bytes,
) -> BffResult<Json<GcReport>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    let req: GcReq = parse_optional_json_body(&body)?;
    Ok(Json(state.backend.run_gc(req.dry_run).await?))
}

async fn cast_list_webhooks(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Query(q): Query<RepoOptQuery>,
) -> BffResult<Json<Vec<CastWebhookItem>>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    Ok(Json(state.backend.list_webhooks(q.repo.as_deref()).await?))
}

async fn cast_create_webhook(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateCastWebhookReq>,
) -> BffResult<Json<CastWebhookItem>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    Ok(Json(state.backend.create_webhook(&req).await?))
}

async fn cast_get_webhook(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<CastWebhookItem>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid webhook identifier"));
    }
    Ok(Json(state.backend.get_webhook(&id).await?))
}

async fn cast_update_webhook(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateCastWebhookReq>,
) -> BffResult<Json<CastWebhookItem>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid webhook identifier"));
    }
    Ok(Json(state.backend.update_webhook(&id, &req).await?))
}

async fn cast_delete_webhook(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid webhook identifier"));
    }
    Ok(Json(state.backend.delete_webhook(&id).await?))
}

async fn cast_webhook_deliveries(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<PaginationQuery>,
) -> BffResult<Json<WebhookDeliveriesPage>> {
    let _ = state.host.require_admin(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid webhook identifier"));
    }
    Ok(Json(
        state
            .backend
            .webhook_deliveries(&id, q.limit, q.offset)
            .await?,
    ))
}

async fn cast_replay_webhook_delivery(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path((id, delivery_id)): Path<(String, String)>,
) -> BffResult<Json<WebhookDeliveryItem>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) || !is_valid_identifier(&delivery_id) {
        return Err(BffError::bad_request(
            "invalid webhook or delivery identifier",
        ));
    }
    Ok(Json(
        state
            .backend
            .replay_webhook_delivery(&id, &delivery_id)
            .await?,
    ))
}

async fn cast_test_webhook(
    State(state): State<Arc<CastRouteState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<WebhookDeliveryItem>> {
    let _ = state.host.require_admin_mutation(&headers, "cast")?;
    if !is_valid_identifier(&id) {
        return Err(BffError::bad_request("invalid webhook identifier"));
    }
    Ok(Json(state.backend.test_webhook(&id).await?))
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

pub struct CastBackend {
    http: reqwest::Client,
    ssh_http: reqwest::Client,
    stream_http: reqwest::Client,
    base_url: String,
    metrics_url: String,
    host_header: Option<String>,
    token: TokenFileLoader,
    cache: BffCache,
    _secrets_dir: Option<PathBuf>,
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
            _secrets_dir: None,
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
        self._secrets_dir = dir;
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

    pub async fn overview_fresh(&self) -> BffResult<CastOverview> {
        self.cache.invalidate("cast:overview").await;
        self.overview().await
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

    pub async fn get_run_summary(&self, run_id: &str) -> BffResult<RunSummary> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/runs/{}", self.base_url, encode_segment(run_id));
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        let obj = val.get("run").filter(|v| v.is_object()).unwrap_or(&val);
        Ok(parse_run_summary(obj.clone()))
    }

    pub async fn job_detail(&self, job_id: &str) -> BffResult<JobDetail> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/jobs/{}", self.base_url, encode_segment(job_id));
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        Ok(parse_job_detail(val))
    }

    pub async fn queues(&self, signed_in: bool) -> BffResult<QueuesState> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/queues", self.base_url);
        let (queues_res, ov_res) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &url,
                None,
                &hdrs,
            ),
            self.overview(),
        );
        let raw = queues_res?;
        let ov = ov_res.ok();
        let repo_by_name: BTreeMap<String, RepoSummary> = ov
            .as_ref()
            .map(|o| {
                o.repos
                    .iter()
                    .map(|r| (r.full_name.clone(), r.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let run_by_id: BTreeMap<String, RunSummary> = ov
            .as_ref()
            .map(|o| o.runs.iter().map(|r| (r.id.clone(), r.clone())).collect())
            .unwrap_or_default();

        let is_visible_repo = |repo_full: &str| -> bool {
            if signed_in {
                return true;
            }
            match repo_by_name.get(repo_full) {
                Some(r) => !r.private,
                None => !repo_by_name.is_empty(),
            }
        };

        let make_repo = |repo_full: &str| -> RepoSummary {
            if let Some(found) = repo_by_name.get(repo_full) {
                return found.clone();
            }
            let (owner, name) = crate::protocol::split_repo(repo_full)
                .map(|(o, n)| (o.to_owned(), n.to_owned()))
                .unwrap_or_else(|| (String::new(), repo_full.to_owned()));
            RepoSummary {
                id: String::new(),
                forge: "pull_based".to_owned(),
                owner,
                name,
                full_name: repo_full.to_owned(),
                enabled: true,
                ..Default::default()
            }
        };

        let mut runs_map: BTreeMap<String, QueueRunEntry> = BTreeMap::new();
        let eval_items = raw
            .get("eval_queue")
            .and_then(|q| q.get("items"))
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();
        for item in &eval_items {
            let id = str_field(item, "id", "run_id");
            if id.is_empty() {
                continue;
            }
            let repo_name = str_field(item, "repo", "repo_name");
            if !signed_in && !repo_name.is_empty() && !is_visible_repo(&repo_name) {
                continue;
            }
            let repo = make_repo(&repo_name);
            let mut run = parse_run_summary(item.clone());
            if run.repo.is_empty() {
                run.repo = repo.full_name.clone();
            }
            if run.repo_id.is_empty() {
                run.repo_id = repo.id.clone();
            }
            runs_map.insert(
                id,
                QueueRunEntry {
                    repo,
                    detail: RunDetail {
                        run,
                        jobs: Vec::new(),
                        eval_warnings: Vec::new(),
                    },
                },
            );
        }

        let build_items = raw
            .get("build_queue")
            .and_then(|q| q.get("items"))
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();
        let mut job_to_run: BTreeMap<String, String> = BTreeMap::new();
        for item in &build_items {
            let job = parse_job_detail(item.clone());
            if job.run_id.is_empty() {
                continue;
            }
            let repo_name = opt_str_field(item, "repo", "repo_name")
                .or_else(|| run_by_id.get(&job.run_id).map(|r| r.repo.clone()))
                .unwrap_or_default();
            if !signed_in && !repo_name.is_empty() && !is_visible_repo(&repo_name) {
                continue;
            }
            let priority = item.get("priority").and_then(|n| n.as_i64()).unwrap_or(0) as i32;
            let entry = runs_map.entry(job.run_id.clone()).or_insert_with(|| {
                let repo = make_repo(&repo_name);
                let run = run_by_id
                    .get(&job.run_id)
                    .cloned()
                    .unwrap_or_else(|| RunSummary {
                        id: job.run_id.clone(),
                        repo_id: repo.id.clone(),
                        repo: repo.full_name.clone(),
                        branch: repo.default_branch.clone(),
                        status: "building".to_owned(),
                        priority,
                        started_at: job.started_at.clone(),
                        created_at: job.started_at.clone().unwrap_or_default(),
                        ..Default::default()
                    });
                QueueRunEntry {
                    repo,
                    detail: RunDetail {
                        run,
                        jobs: Vec::new(),
                        eval_warnings: Vec::new(),
                    },
                }
            });
            job_to_run.insert(job.id.clone(), job.run_id.clone());
            entry.detail.jobs.push(job);
        }

        let pub_items = raw
            .get("publish_queue")
            .and_then(|q| q.get("items"))
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();
        let mut publications = Vec::new();
        for item in &pub_items {
            let entry = parse_publication_entry(item);
            if let Some(ref repo_name) = entry.repo
                && !signed_in
                && !is_visible_repo(repo_name)
            {
                continue;
            }
            if let Some(run_id) = job_to_run.get(&entry.job_id)
                && let Some(run_entry) = runs_map.get_mut(run_id)
                && let Some(job) = run_entry
                    .detail
                    .jobs
                    .iter_mut()
                    .find(|j| j.id == entry.job_id)
            {
                job.publications.push(JobPublication {
                    id: entry.id.clone(),
                    target_cache: entry.target_cache.clone(),
                    pin_name: entry.pin_name.clone(),
                    status: entry.status.clone(),
                    attempts: entry.attempts,
                    last_error: entry.last_error.clone(),
                    next_attempt_at: entry.next_attempt_at.clone(),
                });
            }
            publications.push(entry);
        }

        let mut active_runs: Vec<QueueRunEntry> = runs_map.into_values().collect();
        active_runs.sort_by(|a, b| {
            b.detail
                .run
                .priority
                .cmp(&a.detail.run.priority)
                .then_with(|| a.detail.run.created_at.cmp(&b.detail.run.created_at))
        });

        let builders: Vec<QueueBuilderStatus> = raw
            .get("builders")
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|b| QueueBuilderStatus {
                        name: str_field(b, "name", "name"),
                        systems: parse_string_list(b.get("systems"), Vec::new()),
                        enabled: b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
                        draining: b.get("draining").and_then(|v| v.as_bool()).unwrap_or(false),
                        max_jobs: b.get("max_jobs").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                        active_jobs: b.get("active_jobs").and_then(|v| v.as_u64()).unwrap_or(0)
                            as usize,
                        free_slots: b.get("free_slots").and_then(|v| v.as_u64()).unwrap_or(0)
                            as usize,
                        last_check: opt_ts_field(b, "last_check", "lastCheck"),
                        last_error: opt_str_field(b, "last_error", "lastError"),
                        reachable: b
                            .get("reachable")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let eval_count = raw
            .get("eval_queue")
            .and_then(|q| q.get("count"))
            .and_then(|n| n.as_u64())
            .map(|n| n as usize)
            .unwrap_or(eval_items.len());
        let build_queued = raw
            .get("build_queue")
            .and_then(|q| q.get("queued"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0) as usize;
        let build_running = raw
            .get("build_queue")
            .and_then(|q| q.get("building"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0) as usize;
        let publish_pending = raw
            .get("publish_queue")
            .and_then(|q| q.get("pending"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0) as usize;
        let publish_failed = raw
            .get("publish_queue")
            .and_then(|q| q.get("failed"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0) as usize;

        Ok(QueuesState {
            active_runs,
            builders,
            publications,
            eval_count,
            build_queued,
            build_running,
            publish_pending,
            publish_failed,
        })
    }

    async fn run_with_jobs(&self, run_id: &str) -> BffResult<RunDetail> {
        let hdrs = self.extra_headers();
        let seg = encode_segment(run_id);
        let run_url = format!("{}/api/v1/runs/{seg}", self.base_url);
        let jobs_url = format!(
            "{}/api/v1/runs/{seg}/jobs?include=artifacts&limit=500",
            self.base_url
        );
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
                .or_else(|| v.get("items").and_then(|a| a.as_array()))
                .cloned()
        });
        Ok(parse_run_detail(val, jobs_override))
    }

    pub async fn run_detail(&self, run_id: &str) -> BffResult<RunDetail> {
        self.run_with_jobs(run_id).await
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

    fn build_trigger_body(req: &TriggerRepoReq, include_empty_inputs: bool) -> serde_json::Value {
        let mut obj = serde_json::Map::new();
        if let Some(r) = req
            .r#ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            obj.insert("ref".into(), serde_json::Value::String(r.to_owned()));
        }
        if let Some(b) = req
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            obj.insert("branch".into(), serde_json::Value::String(b.to_owned()));
        }
        if let Some(t) = req.tag.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert("tag".into(), serde_json::Value::String(t.to_owned()));
        }
        if let Some(c) = req
            .commit
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            obj.insert("commit".into(), serde_json::Value::String(c.to_owned()));
        }
        let attrs: Vec<String> = req
            .attributes
            .iter()
            .map(|a| a.trim())
            .filter(|a| !a.is_empty())
            .map(str::to_owned)
            .collect();
        if !attrs.is_empty() {
            obj.insert("attributes".into(), serde_json::json!(attrs));
        }
        if include_empty_inputs || !req.inputs.is_empty() {
            obj.insert("inputs".into(), serde_json::json!(&req.inputs));
        }
        if let Some(p) = req.priority {
            obj.insert("priority".into(), serde_json::json!(p));
        }
        if req.force_rebuild {
            obj.insert("force_rebuild".into(), serde_json::Value::Bool(true));
        }
        serde_json::Value::Object(obj)
    }

    pub async fn dispatch_run(&self, repo: &str, req: &DispatchRunReq) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/dispatch",
            self.base_url,
            encoded_repo(repo)?
        );
        let trig = TriggerRepoReq {
            r#ref: req.r#ref.clone(),
            branch: req.branch.clone(),
            tag: req.tag.clone(),
            commit: req.commit.clone(),
            attributes: req.attributes.clone(),
            inputs: req.inputs.clone(),
            priority: req.priority,
            force_rebuild: req.force_rebuild,
        };
        let body = Self::build_trigger_body(&trig, true);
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

    pub async fn trigger_repo(&self, repo: &str, req: &TriggerRepoReq) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let repo_path = encoded_repo(repo)?;
        let url = format!("{}/api/v1/repos/{repo_path}/trigger", self.base_url);
        let body = Self::build_trigger_body(req, false);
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
        let full_path = encoded_repo(&format!("{owner}/{name}"))?;
        let mut url = format!("{}/badge/{full_path}.svg", self.base_url);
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
        self.attempt_observations_paged(attempt_id, None, None, true)
            .await
    }

    async fn attempt_observations_paged(
        &self,
        attempt_id: &str,
        after: Option<i64>,
        limit: Option<u64>,
        use_auth: bool,
    ) -> BffResult<Vec<AttemptObservation>> {
        let hdrs = self.extra_headers();
        let mut url = format!(
            "{}/api/v1/attempts/{}/observations",
            self.base_url,
            encode_segment(attempt_id)
        );
        let mut sep = '?';
        if let Some(a) = after {
            url.push_str(&format!("{sep}after={a}"));
            sep = '&';
        }
        if let Some(l) = limit {
            url.push_str(&format!("{sep}limit={l}"));
        }
        let val = if use_auth {
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &url,
                None,
                &hdrs,
            )
            .await?
        } else {
            let mut req = self.http.get(&url);
            if let Some(h) = &self.host_header {
                req = req.header("host", h);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("observations fetch failed: {e}")))?;
            if resp.status() == StatusCode::UNAUTHORIZED || resp.status() == StatusCode::FORBIDDEN {
                return Err(BffError::forbidden(
                    "sign in to view observations for this attempt",
                ));
            }
            if !resp.status().is_success() {
                let st = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(BffError::from_upstream_response(st, &text));
            }
            resp.json::<serde_json::Value>()
                .await
                .map_err(|e| BffError::upstream(format!("invalid observations JSON: {e}")))?
        };
        let arr = val
            .get("records")
            .and_then(|a| a.as_array())
            .or_else(|| val.get("observations").and_then(|a| a.as_array()))
            .or_else(|| val.as_array())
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
                let mut url = format!("{base_url}/api/v1/feed?wait=10s");
                if let Some(ref seq) = cursor {
                    url.push_str("&after=");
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
                            .get("cursor")
                            .or_else(|| val.get("seq"))
                            .or_else(|| val.get("last_id"))
                            .and_then(|v| {
                                v.as_str()
                                    .map(str::to_owned)
                                    .or_else(|| v.as_i64().map(|n| n.to_string()))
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
                            cache.invalidate("cast:overview").await;
                            let ev = FeedEvent {
                                seq: cursor.clone(),
                                kind: "poll".to_owned(),
                            };
                            yield Ok(
                                SseEvent::default()
                                    .event("feed")
                                    .data(serde_json::to_string(&ev).unwrap_or_default()),
                            );
                        }
                    }
                    Ok(resp) if resp.status() == StatusCode::GONE => {
                        let text = resp.text().await.unwrap_or_default();
                        let val: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                        cursor = val.get("cursor").and_then(|v| {
                            v.as_str()
                                .map(str::to_owned)
                                .or_else(|| v.as_i64().map(|n| n.to_string()))
                        });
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
                    }
                    _ => {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        cache.invalidate("cast:overview").await;
                        let ev = FeedEvent {
                            seq: cursor.clone(),
                            kind: "poll".to_owned(),
                        };
                        yield Ok(
                            SseEvent::default()
                                .event("feed")
                                .data(serde_json::to_string(&ev).unwrap_or_default()),
                        );
                    }
                }
            }
        };
        Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10)))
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

    pub async fn update_repo(&self, repo: &str, req: &UpdateRepoReq) -> BffResult<ActionResult> {
        if let Some(ref u) = req.url
            && !is_valid_git_url(u.trim())
        {
            return Err(BffError::bad_request("invalid git URL"));
        }
        if let Some(ref b) = req.default_branch
            && !is_valid_branch(b.trim())
        {
            return Err(BffError::bad_request("invalid default branch"));
        }
        if let Some(interval) = req.poll_interval_secs
            && !(30..=86_400).contains(&interval)
        {
            return Err(BffError::bad_request(
                "poll_interval_secs must be between 30 and 86400",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/repos/{}", self.base_url, encoded_repo(repo)?);
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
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
        let message = match (
            req.enabled,
            req.url.is_none()
                && req.default_branch.is_none()
                && req.poll_interval_secs.is_none()
                && req.private.is_none()
                && req.description.is_none()
                && req.default_priority.is_none()
                && req.build_timeout_secs.is_none()
                && req.eval_timeout_secs.is_none()
                && req.max_concurrent_jobs.is_none()
                && req.retention_run_age_secs.is_none()
                && req.retention_runs_per_repo.is_none(),
        ) {
            (Some(en), true) => format!("{repo} {}", if en { "enabled" } else { "disabled" }),
            _ => format!("updated {repo}"),
        };
        Ok(ActionResult {
            ok: true,
            message,
            redirect: None,
        })
    }

    pub async fn set_repo_enabled(&self, repo: &str, enabled: bool) -> BffResult<ActionResult> {
        self.update_repo(
            repo,
            &UpdateRepoReq {
                enabled: Some(enabled),
                ..Default::default()
            },
        )
        .await
    }

    async fn repo_refs(&self, repo: &str, q: &RefsListQuery) -> BffResult<RepoRefsPage> {
        let hdrs = self.extra_headers();
        let mut url = format!(
            "{}/api/v1/repos/{}/refs",
            self.base_url,
            encoded_repo(repo)?
        );
        let mut sep = '?';
        if let Some(ref k) = q.kind {
            url.push_str(&format!("{sep}kind={}", encode_segment(k)));
            sep = '&';
        }
        if let Some(ref needle) = q.q {
            url.push_str(&format!("{sep}q={}", encode_segment(needle)));
            sep = '&';
        }
        if let Some(lim) = q.limit {
            url.push_str(&format!("{sep}limit={lim}"));
            sep = '&';
        }
        if let Some(off) = q.offset {
            url.push_str(&format!("{sep}offset={off}"));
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
        let items: Vec<RepoRefItem> = val
            .get("items")
            .and_then(|a| a.as_array())
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|r| RepoRefItem {
                kind: str_field(&r, "kind", "kind"),
                name: str_field(&r, "name", "name"),
                commit_oid: str_field(&r, "commit_oid", "commit"),
                last_seen_at: opt_ts_field(&r, "last_seen_at", "lastSeenAt"),
                latest_run_id: opt_str_field(&r, "latest_run_id", "latestRunId"),
                latest_run_status: opt_str_field(&r, "latest_run_status", "latestRunStatus")
                    .map(|s| normalize_status(&s)),
                latest_run_at: opt_ts_field(&r, "latest_run_at", "latestRunAt"),
            })
            .collect();
        Ok(RepoRefsPage {
            total: val
                .get("total")
                .and_then(|n| n.as_u64())
                .map(|n| n as usize)
                .unwrap_or(items.len()),
            limit: val.get("limit").and_then(|n| n.as_u64()).unwrap_or(50) as usize,
            offset: val.get("offset").and_then(|n| n.as_u64()).unwrap_or(0) as usize,
            has_more: val
                .get("has_more")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            items,
        })
    }

    pub async fn repo_flake_inputs(
        &self,
        repo: &str,
        reference: Option<&str>,
    ) -> BffResult<FlakeInputsSnapshot> {
        let hdrs = self.extra_headers();
        let mut url = format!(
            "{}/api/v1/repos/{}/flake-inputs",
            self.base_url,
            encoded_repo(repo)?
        );
        if let Some(r) = reference.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("?ref=");
            url.push_str(&encode_segment(r));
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
        Ok(serde_json::from_value(val).unwrap_or_default())
    }

    pub async fn run_flake_inputs(&self, run_id: &str) -> BffResult<FlakeInputsSnapshot> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/flake-inputs",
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
        Ok(serde_json::from_value(val).unwrap_or_default())
    }

    async fn repo_outputs(&self, repo: &str, q: &OutputsListQuery) -> BffResult<RepoOutputsPage> {
        let hdrs = self.extra_headers();
        let mut url = format!(
            "{}/api/v1/repos/{}/outputs",
            self.base_url,
            encoded_repo(repo)?
        );
        let mut sep = '?';
        if let Some(ref r) = q.r#ref {
            url.push_str(&format!("{sep}ref={}", encode_segment(r)));
            sep = '&';
        }
        if let Some(ref rid) = q.run_id {
            url.push_str(&format!("{sep}run_id={}", encode_segment(rid)));
            sep = '&';
        }
        if let Some(ref sys) = q.system {
            url.push_str(&format!("{sep}system={}", encode_segment(sys)));
            sep = '&';
        }
        if let Some(lim) = q.limit {
            url.push_str(&format!("{sep}limit={lim}"));
            sep = '&';
        }
        if let Some(off) = q.offset {
            url.push_str(&format!("{sep}offset={off}"));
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
        let items: Vec<RepoOutputItem> = val
            .get("items")
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|o| RepoOutputItem {
                job_id: str_field(&o, "job_id", "id"),
                run_id: str_field(&o, "run_id", "runId"),
                attr: str_field(&o, "attr", "attribute"),
                system: str_field(&o, "system", "system"),
                drv_path: opt_str_field(&o, "drv_path", "drvPath"),
                out_path: opt_str_field(&o, "out_path", "outPath"),
                last_status: normalize_status(&str_field(&o, "last_status", "status")),
                cache_status: str_field(&o, "cache_status", "cacheStatus"),
                last_duration_ms: o.get("last_duration_ms").and_then(|n| n.as_i64()),
            })
            .collect();
        Ok(RepoOutputsPage {
            run_id: opt_str_field(&val, "run_id", "runId"),
            r#ref: opt_str_field(&val, "ref", "branch"),
            commit: opt_str_field(&val, "commit", "commit"),
            total: val
                .get("total")
                .and_then(|n| n.as_u64())
                .map(|n| n as usize)
                .unwrap_or(items.len()),
            limit: val.get("limit").and_then(|n| n.as_u64()).unwrap_or(50) as usize,
            offset: val.get("offset").and_then(|n| n.as_u64()).unwrap_or(0) as usize,
            has_more: val
                .get("has_more")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            items,
        })
    }

    pub async fn repo_schedules(&self, repo: &str) -> BffResult<Vec<ScheduleEntry>> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/schedules",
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
        Ok(parse_schedule_list(val))
    }

    pub async fn global_schedules(&self, repo: Option<&str>) -> BffResult<Vec<ScheduleEntry>> {
        let hdrs = self.extra_headers();
        let mut url = format!("{}/api/v1/schedules", self.base_url);
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("?repo=");
            url.push_str(&encode_segment(r));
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
        Ok(parse_schedule_list(val))
    }

    pub async fn schedule_action(
        &self,
        repo: &str,
        schedule: &str,
        action: &str,
    ) -> BffResult<ActionResult> {
        if !is_valid_identifier(schedule) {
            return Err(BffError::bad_request("invalid schedule name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/repos/{}/schedules/{}/{action}",
            self.base_url,
            encoded_repo(repo)?,
            encode_segment(schedule)
        );
        let text =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let run_id = parsed
            .get("run_id")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        if action == "fire" {
            self.cache.invalidate("cast:overview").await;
        }
        Ok(ActionResult {
            ok: true,
            message: format!("schedule '{schedule}' {action}d"),
            redirect: run_id,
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
        self.trigger_repo(
            &req.repo,
            &TriggerRepoReq {
                branch: req.branch.clone(),
                commit: req.commit.clone(),
                ..Default::default()
            },
        )
        .await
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
        self.cancel_all_runs_scoped(None).await
    }

    pub async fn cancel_all_runs_scoped(&self, repo: Option<&str>) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let mut url = format!("{}/api/v1/runs/cancel-all", self.base_url);
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("?repo=");
            url.push_str(&encode_segment(r));
        }
        let text =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("cast:overview").await;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let count = parsed
            .get("cancelled")
            .and_then(|n| n.as_u64())
            .unwrap_or(0);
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
        self.restart_run_with_options(run_id, &RestartRunReq::default())
            .await
    }

    pub async fn restart_run_with_options(
        &self,
        run_id: &str,
        req: &RestartRunReq,
    ) -> BffResult<ActionResult> {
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
        let body = if req.failed_only || req.priority.is_some() {
            Some(serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?)
        } else {
            None
        };
        let text = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            body.as_ref(),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("cast:overview").await;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let next_id = parsed
            .get("run_id")
            .or_else(|| parsed.get("id"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        Ok(ActionResult {
            ok: true,
            message: if req.failed_only {
                "build: failed jobs restarted".to_owned()
            } else {
                "build: restart sent".to_owned()
            },
            redirect: next_id,
        })
    }

    pub async fn delete_run(&self, run_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/runs/{}", self.base_url, encode_segment(run_id));
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted build {}", &run_id[..run_id.len().min(8)]),
            redirect: None,
        })
    }

    pub async fn compare_runs(&self, from: &str, to: &str) -> BffResult<RunCompareResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/compare?from={}&to={}",
            self.base_url,
            encode_segment(from),
            encode_segment(to)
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
        let from_run = val
            .get("from")
            .cloned()
            .map(parse_run_summary)
            .unwrap_or_default();
        let to_run = val
            .get("to")
            .cloned()
            .map(parse_run_summary)
            .unwrap_or_default();
        let summary = val
            .get("summary")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let jobs = val
            .get("jobs")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let flake_inputs = val
            .get("flake_inputs")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        Ok(RunCompareResult {
            from: from_run,
            to: to_run,
            summary,
            jobs,
            flake_inputs,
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

    pub async fn cancel_job(&self, job_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/jobs/{}/cancel",
            self.base_url,
            encode_segment(job_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("cancelled job {}", &job_id[..job_id.len().min(8)]),
            redirect: None,
        })
    }

    pub async fn job_provenance(&self, job_id: &str) -> BffResult<ProvenanceList> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/jobs/{}/provenance",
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
        Ok(parse_provenance_list(val))
    }

    pub async fn run_provenance(&self, run_id: &str) -> BffResult<ProvenanceList> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/provenance",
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
        Ok(parse_provenance_list(val))
    }

    pub async fn verify_provenance(
        &self,
        req: &ProvenanceVerifyReq,
    ) -> BffResult<ProvenanceVerifyResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/provenance/verify", self.base_url);
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await
    }

    async fn list_publications(&self, q: &PublicationsListQuery) -> BffResult<PublicationsPage> {
        let hdrs = self.extra_headers();
        let mut url = format!("{}/api/v1/publications", self.base_url);
        let mut sep = '?';
        if let Some(ref st) = q.status {
            url.push_str(&format!("{sep}status={}", encode_segment(st)));
            sep = '&';
        }
        if let Some(ref repo) = q.repo {
            url.push_str(&format!("{sep}repo={}", encode_segment(repo)));
            sep = '&';
        }
        if let Some(ref rid) = q.run_id {
            url.push_str(&format!("{sep}run_id={}", encode_segment(rid)));
            sep = '&';
        }
        if let Some(ref ep) = q.endpoint {
            url.push_str(&format!("{sep}endpoint={}", encode_segment(ep)));
            sep = '&';
        }
        if let Some(lim) = q.limit {
            url.push_str(&format!("{sep}limit={lim}"));
            sep = '&';
        }
        if let Some(off) = q.offset {
            url.push_str(&format!("{sep}offset={off}"));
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
        let items: Vec<PublicationEntry> = val
            .get("items")
            .and_then(|a| a.as_array())
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(parse_publication_entry)
            .collect();
        Ok(PublicationsPage {
            total: val
                .get("total")
                .and_then(|n| n.as_u64())
                .map(|n| n as usize)
                .unwrap_or(items.len()),
            limit: val.get("limit").and_then(|n| n.as_u64()).unwrap_or(50) as usize,
            offset: val.get("offset").and_then(|n| n.as_u64()).unwrap_or(0) as usize,
            has_more: val
                .get("has_more")
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            items,
        })
    }

    pub async fn retry_failed_publications(
        &self,
        req: &RetryFailedPublicationsReq,
    ) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/publications/retry-failed", self.base_url);
        let body = if req.repo.is_some() || req.run_id.is_some() {
            Some(serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?)
        } else {
            None
        };
        let text = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            body.as_ref(),
            &hdrs,
        )
        .await?;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let retried = parsed.get("retried").and_then(|n| n.as_u64()).unwrap_or(0);
        Ok(ActionResult {
            ok: true,
            message: format!("requeued {retried} failed publication(s)"),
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

    pub async fn override_publication(&self, pub_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/publications/{}/override",
            self.base_url,
            encode_segment(pub_id)
        );
        match send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await {
            Ok(_) => Ok(ActionResult {
                ok: true,
                message: format!("overrode pin claim and requeued upload {pub_id}"),
                redirect: None,
            }),
            Err(err) if matches!(err.0.status, 404 | 405) => {
                // Fallback for older cast servers: release matching pin claim then retry.
                let page = self
                    .list_publications(&PublicationsListQuery {
                        status: Some("failed".to_owned()),
                        limit: Some(200),
                        ..Default::default()
                    })
                    .await
                    .ok();
                if let Some(pin_name) = page
                    .into_iter()
                    .flat_map(|p| p.items)
                    .find(|p| p.id == pub_id)
                    .and_then(|p| p.pin_name)
                {
                    let claims = self.list_pins().await.unwrap_or_default();
                    for claim in claims
                        .into_iter()
                        .filter(|c| c.pin_name.as_deref() == Some(pin_name.as_str()))
                    {
                        let _ = self.delete_pin(&claim.key).await;
                    }
                }
                let _ = self.retry_publication(pub_id).await?;
                Ok(ActionResult {
                    ok: true,
                    message: format!("released pin claim and requeued upload {pub_id}"),
                    redirect: None,
                })
            }
            Err(err) => Err(err),
        }
    }

    pub async fn cancel_failed_publications(
        &self,
        req: &RetryFailedPublicationsReq,
    ) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/publications/cancel-failed", self.base_url);
        let body = if req.repo.is_some() || req.run_id.is_some() {
            Some(serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?)
        } else {
            None
        };
        let text = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            body.as_ref(),
            &hdrs,
        )
        .await?;
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let cancelled = parsed
            .get("cancelled")
            .and_then(|n| n.as_u64())
            .unwrap_or(0);
        Ok(ActionResult {
            ok: true,
            message: format!("cancelled {cancelled} failed upload(s)"),
            redirect: None,
        })
    }

    pub async fn cancel_publication(&self, pub_id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/publications/{}/cancel",
            self.base_url,
            encode_segment(pub_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("cancelled upload {pub_id}"),
            redirect: None,
        })
    }

    pub async fn job_log(&self, job_id: &str) -> BffResult<String> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/jobs/{}/log?tail=2000&timestamps=true",
            self.base_url,
            encode_segment(job_id)
        );
        send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await
    }

    pub async fn run_log(&self, run_id: &str) -> BffResult<String> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/runs/{}/log?tail=2000&timestamps=true",
            self.base_url,
            encode_segment(run_id)
        );
        send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await
    }

    async fn proxy_log(&self, kind: &str, id: &str, q: &LogProxyQuery) -> BffResult<Response> {
        let base_path = if kind == "run" {
            format!("{}/api/v1/runs/{}/log", self.base_url, encode_segment(id))
        } else {
            format!("{}/api/v1/jobs/{}/log", self.base_url, encode_segment(id))
        };
        if q.wants_download() {
            let url = format!("{base_path}?download=1");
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
                .map_err(|e| BffError::upstream(format!("log download failed: {e}")))?;
            if !resp.status().is_success() {
                let st = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(BffError::from_upstream_response(st, &text));
            }
            let body = Body::from_stream(resp.bytes_stream());
            let mut out = Response::new(body);
            out.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let safe_id = id.replace(['"', '\r', '\n', '/'], "_");
            if let Ok(hv) =
                HeaderValue::from_str(&format!("attachment; filename=\"{safe_id}.log\""))
            {
                out.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
            }
            return Ok(out);
        }

        let hdrs = self.extra_headers();
        if let Some(ref needle) = q.q {
            let mut url = format!("{base_path}?q={}", encode_segment(needle));
            if let Some(off) = q.offset {
                url.push_str(&format!("&offset={off}"));
            }
            if let Some(lim) = q.limit {
                url.push_str(&format!("&limit={lim}"));
            }
            let val: LogSearchResponse =
                send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs)
                    .await?;
            return Ok(Json(val).into_response());
        }

        let mut url = base_path;
        let mut sep = '?';
        let has_slice =
            q.tail.is_some() || q.head.is_some() || q.offset.is_some() || q.limit.is_some();
        if let Some(tail) = q.tail {
            url.push_str(&format!("{sep}tail={tail}"));
            sep = '&';
        } else if let Some(head) = q.head {
            url.push_str(&format!("{sep}head={head}"));
            sep = '&';
        } else if has_slice {
            if let Some(off) = q.offset {
                url.push_str(&format!("{sep}offset={off}"));
                sep = '&';
            }
            if let Some(lim) = q.limit {
                url.push_str(&format!("{sep}limit={lim}"));
                sep = '&';
            }
        } else {
            url.push_str(&format!("{sep}tail=2000"));
            sep = '&';
        }
        let show_ts = q.timestamps.unwrap_or(true);
        if show_ts {
            url.push_str(&format!("{sep}timestamps=true"));
        }
        let text =
            send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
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
        let builders_url = format!(
            "{}/api/v1/builders?include=capabilities,policy",
            self.base_url
        );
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
        let raw_builders = builders_res
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("builders").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default();

        let mut builders = Vec::with_capacity(raw_builders.len());
        let mut capabilities: BTreeMap<String, BTreeMap<String, CapabilityRecord>> =
            BTreeMap::new();
        let mut policies: BTreeMap<String, BuilderPolicy> = BTreeMap::new();
        for raw in raw_builders {
            let b = parse_builder(raw.clone());
            if let Some(arr) = raw.get("capabilities").and_then(|a| a.as_array()) {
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
                if !map.is_empty() {
                    capabilities.insert(b.name.clone(), map);
                }
            }
            if let Some(pol) = raw.get("policy").filter(|v| v.is_object()) {
                policies.insert(b.name.clone(), parse_builder_policy(pol));
            }
            builders.push(b);
        }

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

        Ok(BuildersState {
            builders,
            systems,
            capabilities,
            policies,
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
        let systems: Vec<String> = req
            .systems
            .iter()
            .map(|s| s.trim())
            .filter(|s| is_valid_system(s))
            .map(str::to_owned)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/builders", self.base_url);
        let body = serde_json::json!({
            "name": name,
            "address": address,
            "user": user,
            "jobs": req.jobs.max(1),
            "speed": req.speed.max(1),
            "features": req.features,
            "systems": systems,
            "host_key": supplied_key,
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

    pub async fn update_builder(&self, req: &BuilderInput) -> BffResult<ActionResult> {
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
        let systems: Vec<String> = req
            .systems
            .iter()
            .map(|s| s.trim())
            .filter(|s| is_valid_system(s))
            .map(str::to_owned)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut obj = serde_json::Map::new();
        obj.insert("address".into(), serde_json::json!(address));
        obj.insert("user".into(), serde_json::json!(user));
        obj.insert("jobs".into(), serde_json::json!(req.jobs.max(1)));
        obj.insert("speed".into(), serde_json::json!(req.speed.max(1)));
        obj.insert("features".into(), serde_json::json!(req.features));
        obj.insert("enabled".into(), serde_json::json!(req.enabled));
        if !systems.is_empty() {
            obj.insert("systems".into(), serde_json::json!(systems));
        }
        if !supplied_key.is_empty() {
            obj.insert("host_key".into(), serde_json::json!(supplied_key));
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/builders/{}", self.base_url, encode_segment(name));
        let body = serde_json::Value::Object(obj);
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("updated {name}"),
            redirect: None,
        })
    }

    pub async fn set_builder_draining(
        &self,
        name: &str,
        draining: bool,
    ) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let action = if draining { "drain" } else { "undrain" };
        let url = format!(
            "{}/api/v1/builders/{}/{}",
            self.base_url,
            encode_segment(name),
            action
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        Ok(ActionResult {
            ok: true,
            message: if draining {
                format!("draining {name}")
            } else {
                format!("resumed {name}")
            },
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
                if let Some(reachable) = parsed.get("reachable").and_then(|v| v.as_bool()) {
                    if reachable {
                        self.record_check(format!("machine:{name}"), "reachable");
                        return Ok(ActionResult {
                            ok: true,
                            message: format!("checked {name}: reachable"),
                            redirect: None,
                        });
                    }
                    let err_detail = parsed
                        .get("error")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("unreachable");
                    self.record_check(format!("machine:{name}"), format!("failed: {err_detail}"));
                    return Ok(ActionResult {
                        ok: false,
                        message: format!("checked {name}: unreachable — {err_detail}"),
                        redirect: None,
                    });
                }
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
        let builder = req.builder_name.trim();
        if builder.is_empty() {
            return self.delete_system(system).await;
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/systems/{}",
            self.base_url,
            encode_segment(system)
        );
        let body = serde_json::json!({ "builder": builder });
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
            message: format!("{system} builds on {builder}"),
            redirect: None,
        })
    }

    pub async fn delete_system(&self, system: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/systems/{}",
            self.base_url,
            encode_segment(system)
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("{system} unassigned"),
            redirect: None,
        })
    }

    pub async fn list_daemon_secrets(&self) -> BffResult<Vec<DaemonSecretStatus>> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/daemon/credentials", self.base_url);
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
            .or_else(|| val.get("credentials").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        let mut by_name: BTreeMap<String, (bool, Option<String>)> = BTreeMap::new();
        for item in &arr {
            let name = str_field(item, "name", "name");
            if name.is_empty() {
                continue;
            }
            let configured = item
                .get("configured")
                .or_else(|| item.get("saved"))
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            let updated_at = opt_ts_field(item, "updated_at", "updatedAt");
            by_name.insert(name, (configured, updated_at));
        }
        let mut out: Vec<DaemonSecretStatus> = DAEMON_SECRET_FIELDS
            .iter()
            .map(|(name, label)| {
                let (saved, updated_at) = by_name.remove(*name).unwrap_or((false, None));
                DaemonSecretStatus {
                    name: (*name).to_owned(),
                    label: (*label).to_owned(),
                    saved,
                    updated_at,
                }
            })
            .collect();
        for (name, (saved, updated_at)) in by_name {
            out.push(DaemonSecretStatus {
                label: name.clone(),
                name,
                saved,
                updated_at,
            });
        }
        Ok(out)
    }

    pub async fn save_daemon_secrets(
        &self,
        values: &BTreeMap<String, String>,
    ) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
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
            let url = format!(
                "{}/api/v1/daemon/credentials/{}",
                self.base_url,
                encode_segment(name)
            );
            let body = serde_json::json!({ "value": trimmed });
            let _ = send_text_with_token(
                &self.http,
                &self.token,
                Method::PUT,
                &url,
                Some(&body),
                &hdrs,
            )
            .await?;
            count += 1;
        }
        Ok(ActionResult {
            ok: true,
            message: if count > 0 {
                format!("saved {count} credential(s)")
            } else {
                "nothing changed".to_owned()
            },
            redirect: None,
        })
    }

    pub async fn delete_daemon_secret(&self, name: &str) -> BffResult<ActionResult> {
        if !DAEMON_SECRET_FIELDS.iter().any(|(k, _)| *k == name) {
            return Err(BffError::bad_request(format!(
                "Unknown secret field: {name}"
            )));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/daemon/credentials/{}",
            self.base_url,
            encode_segment(name)
        );
        match send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs).await
        {
            Ok(_) => {}
            Err(err) if err.0.status == 404 => {}
            Err(err) => return Err(err),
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
                    environment: opt_str_field(&s, "environment", "env"),
                    description: opt_str_field(&s, "description", "desc"),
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

    pub async fn patch_secret(&self, name: &str, req: &PatchSecretReq) -> BffResult<ActionResult> {
        let name = name.trim();
        if !is_valid_secret_name(name) {
            return Err(BffError::bad_request(
                "secret name must be uppercase [A-Z][A-Z0-9_]*",
            ));
        }
        let mut obj = serde_json::Map::new();
        if let Some(ref refs) = req.refs {
            let cleaned: Vec<String> = refs
                .iter()
                .map(|r| r.trim())
                .filter(|r| !r.is_empty())
                .map(str::to_owned)
                .collect();
            if cleaned.is_empty() {
                return Err(BffError::bad_request("refs cannot be empty"));
            }
            obj.insert("refs".into(), serde_json::json!(cleaned));
        }
        if let Some(ref env) = req.environment {
            obj.insert("environment".into(), serde_json::json!(env));
        }
        if let Some(ref desc) = req.description {
            obj.insert("description".into(), serde_json::json!(desc));
        }
        if obj.is_empty() {
            return Err(BffError::bad_request("no fields to update"));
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
        let body = serde_json::Value::Object(obj);
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("secret '{name}' updated"),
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

    pub async fn analytics_overview(&self, days: Option<u64>) -> BffResult<CastAnalytics> {
        let hdrs = self.extra_headers();
        let mut url = format!("{}/api/v1/analytics/overview", self.base_url);
        if let Some(d) = days {
            url.push_str(&format!("?days={d}"));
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
        Ok(serde_json::from_value(val).unwrap_or_default())
    }

    pub async fn analytics_repo(&self, repo: &str, days: Option<u64>) -> BffResult<CastAnalytics> {
        let hdrs = self.extra_headers();
        let mut url = format!(
            "{}/api/v1/analytics/repos/{}",
            self.base_url,
            encoded_repo(repo)?
        );
        if let Some(d) = days {
            url.push_str(&format!("?days={d}"));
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
        Ok(serde_json::from_value(val).unwrap_or_default())
    }

    pub async fn list_tokens(&self) -> BffResult<Vec<CastTokenItem>> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/tokens", self.base_url);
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
            .or_else(|| val.get("tokens").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .map(|t| CastTokenItem {
                jti: str_field(&t, "jti", "jti"),
                subject: str_field(&t, "subject", "sub"),
                name: str_field(&t, "name", "name"),
                scopes: t.get("scopes").cloned().unwrap_or(serde_json::Value::Null),
                expires_at: opt_ts_field(&t, "expires_at", "expiresAt"),
                revoked: t.get("revoked").and_then(|b| b.as_bool()).unwrap_or(false),
                issued_by: str_field(&t, "issued_by", "issuedBy"),
            })
            .collect())
    }

    pub async fn create_token(&self, req: &CreateCastTokenReq) -> BffResult<CreatedCastToken> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/tokens", self.base_url);
        let body = serde_json::to_value(req)
            .map_err(|e| BffError::bad_request(format!("invalid token request: {e}")))?;
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(CreatedCastToken {
            token: str_field(&val, "token", "token"),
            jti: str_field(&val, "jti", "jti"),
            subject: str_field(&val, "subject", "sub"),
            name: str_field(&val, "name", "name"),
            alg: str_field(&val, "alg", "alg"),
            admin: val.get("admin").and_then(|b| b.as_bool()).unwrap_or(false),
            expires_at: opt_ts_field(&val, "expires_at", "expiresAt"),
        })
    }

    pub async fn revoke_token(&self, jti: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/tokens/{}", self.base_url, encode_segment(jti));
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("revoked token {jti}"),
            redirect: None,
        })
    }

    pub async fn run_gc(&self, dry_run: bool) -> BffResult<GcReport> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/gc", self.base_url);
        let body = serde_json::json!({ "dry_run": dry_run });
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(serde_json::from_value(val).unwrap_or_default())
    }

    pub async fn list_webhooks(&self, repo: Option<&str>) -> BffResult<Vec<CastWebhookItem>> {
        let hdrs = self.extra_headers();
        let mut url = format!("{}/api/v1/webhooks", self.base_url);
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("?repo=");
            url.push_str(&encode_segment(r));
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
            .or_else(|| val.get("items").and_then(|a| a.as_array()))
            .or_else(|| val.get("webhooks").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr.into_iter().map(parse_webhook_item).collect())
    }

    pub async fn create_webhook(&self, req: &CreateCastWebhookReq) -> BffResult<CastWebhookItem> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/webhooks", self.base_url);
        let mut obj = serde_json::Map::new();
        obj.insert("url".into(), serde_json::json!(req.url.trim()));
        if let Some(ref r) = req.repo
            && !r.trim().is_empty()
        {
            obj.insert("repo".into(), serde_json::json!(r.trim()));
        }
        if !req.format.trim().is_empty() {
            obj.insert("format".into(), serde_json::json!(req.format.trim()));
        }
        if !req.events.is_empty() {
            obj.insert("events".into(), serde_json::json!(req.events));
        }
        if let Some(ref s) = req.secret
            && !s.trim().is_empty()
        {
            obj.insert("secret".into(), serde_json::json!(s.trim()));
        }
        obj.insert("enabled".into(), serde_json::Value::Bool(req.enabled));
        let body = serde_json::Value::Object(obj);
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(parse_webhook_item(val))
    }

    pub async fn get_webhook(&self, id: &str) -> BffResult<CastWebhookItem> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/webhooks/{}", self.base_url, encode_segment(id));
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await?;
        Ok(parse_webhook_item(val))
    }

    pub async fn update_webhook(
        &self,
        id: &str,
        req: &UpdateCastWebhookReq,
    ) -> BffResult<CastWebhookItem> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/webhooks/{}", self.base_url, encode_segment(id));
        let mut obj = serde_json::Map::new();
        if let Some(ref u) = req.url {
            obj.insert("url".into(), serde_json::json!(u.trim()));
        }
        if let Some(ref f) = req.format {
            obj.insert("format".into(), serde_json::json!(f.trim()));
        }
        if let Some(ref ev) = req.events {
            obj.insert("events".into(), serde_json::json!(ev));
        }
        if let Some(ref s) = req.secret {
            obj.insert("secret".into(), serde_json::json!(s));
        }
        if let Some(en) = req.enabled {
            obj.insert("enabled".into(), serde_json::Value::Bool(en));
        }
        let body = serde_json::Value::Object(obj);
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(parse_webhook_item(val))
    }

    pub async fn delete_webhook(&self, id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/webhooks/{}", self.base_url, encode_segment(id));
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted webhook {id}"),
            redirect: None,
        })
    }

    pub async fn webhook_deliveries(
        &self,
        id: &str,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> BffResult<WebhookDeliveriesPage> {
        let hdrs = self.extra_headers();
        let mut qs = Vec::new();
        if let Some(l) = limit {
            qs.push(format!("limit={l}"));
        }
        if let Some(o) = offset {
            qs.push(format!("offset={o}"));
        }
        let mut url = format!(
            "{}/api/v1/webhooks/{}/deliveries",
            self.base_url,
            encode_segment(id)
        );
        if !qs.is_empty() {
            url.push('?');
            url.push_str(&qs.join("&"));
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
        let items: Vec<WebhookDeliveryItem> = val
            .as_array()
            .or_else(|| val.get("items").and_then(|a| a.as_array()))
            .or_else(|| val.get("deliveries").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(parse_webhook_delivery)
            .collect();
        let total = val
            .get("total")
            .and_then(|n| n.as_u64())
            .map(|n| n as usize)
            .unwrap_or(items.len());
        let page_limit = val
            .get("limit")
            .and_then(|n| n.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| limit.unwrap_or(items.len()));
        let page_offset = val
            .get("offset")
            .and_then(|n| n.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| offset.unwrap_or(0));
        let has_more = val
            .get("has_more")
            .and_then(|b| b.as_bool())
            .unwrap_or(page_offset + items.len() < total);
        Ok(WebhookDeliveriesPage {
            items,
            total,
            limit: page_limit,
            offset: page_offset,
            has_more,
        })
    }

    pub async fn replay_webhook_delivery(
        &self,
        id: &str,
        delivery_id: &str,
    ) -> BffResult<WebhookDeliveryItem> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/webhooks/{}/deliveries/{}/replay",
            self.base_url,
            encode_segment(id),
            encode_segment(delivery_id)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            None,
            &hdrs,
        )
        .await?;
        Ok(parse_webhook_delivery(val))
    }

    pub async fn test_webhook(&self, id: &str) -> BffResult<WebhookDeliveryItem> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/webhooks/{}/test",
            self.base_url,
            encode_segment(id)
        );
        let val = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            None,
            &hdrs,
        )
        .await?;
        Ok(parse_webhook_delivery(val))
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
        lua_override: raw
            .get("lua_override")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        effective_source: opt_str_field(&raw, "effective_source", "effectiveSource")
            .unwrap_or_default(),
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
            .or_else(|| v.get("poll_interval_secs"))
            .or_else(|| v.get("pollInterval"))
            .and_then(|n| n.as_u64())
            .unwrap_or(60),
        created_at: ts_field(&v, "created_at", "createdAt"),
        description: opt_str_field(&v, "description", "description"),
        default_priority: v
            .get("default_priority")
            .and_then(|n| n.as_i64())
            .map(|n| n as i32),
        build_timeout_secs: v.get("build_timeout_secs").and_then(|n| n.as_i64()),
        eval_timeout_secs: v.get("eval_timeout_secs").and_then(|n| n.as_i64()),
        max_concurrent_jobs: v
            .get("max_concurrent_jobs")
            .and_then(|n| n.as_i64())
            .map(|n| n as i32),
        retention_run_age_secs: v.get("retention_run_age_secs").and_then(|n| n.as_i64()),
        retention_runs_per_repo: v
            .get("retention_runs_per_repo")
            .and_then(|n| n.as_i64())
            .map(|n| n as i32),
        credentials_ref: opt_str_field(&v, "credentials_ref", "credentialsRef"),
        latest_tag: opt_str_field(&v, "latest_tag", "latestTag"),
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
    let raw_branch = opt_str_field(&v, "branch", "ref")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".to_owned());
    let branch_tag = raw_branch
        .strip_prefix("refs/tags/")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let branch = raw_branch
        .strip_prefix("refs/heads/")
        .or_else(|| raw_branch.strip_prefix("refs/tags/"))
        .unwrap_or(&raw_branch)
        .to_owned();
    let mut tags: Vec<String> = v
        .get("tags")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.strip_prefix("refs/tags/").unwrap_or(s).trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let tag = opt_str_field(&v, "tag", "version")
        .or_else(|| trigger.as_ref().and_then(|t| t.tag.clone()))
        .or(branch_tag)
        .map(|s| s.strip_prefix("refs/tags/").unwrap_or(&s).trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| tags.first().cloned());
    if let Some(ref primary) = tag
        && !tags.iter().any(|x| x == primary)
    {
        tags.insert(0, primary.clone());
    }
    RunSummary {
        id: str_field(&v, "id", "id"),
        number: v
            .get("run_number")
            .or_else(|| v.get("number"))
            .and_then(|n| n.as_i64()),
        parent_run_id: opt_str_field(&v, "parent_run_id", "parentRunId"),
        attempt: v.get("attempt").and_then(|n| n.as_i64()).unwrap_or(1) as i32,
        repo_id: str_field(&v, "repo_id", "repoId"),
        repo: str_field(&v, "repo", "repo_name"),
        branch,
        tag,
        tags,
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
            .get("source_run_id")
            .or_else(|| obj.get("run_id"))
            .or_else(|| obj.get("runId"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let job_id = obj
            .get("source_job_id")
            .or_else(|| obj.get("job_id"))
            .or_else(|| obj.get("jobId"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let log_id = obj
            .get("source_log_id")
            .or_else(|| obj.get("log_id"))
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

fn parse_manifest_candidates(v: Option<&serde_json::Value>) -> Vec<String> {
    let Some(arr) = v.and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            if let Some(s) = item.as_str() {
                return Some(s.to_owned());
            }
            item.get("name")
                .or_else(|| item.get("endpoint"))
                .and_then(|x| x.as_str())
                .map(str::to_owned)
        })
        .collect()
}

fn parse_manifest_inputs(v: Option<&serde_json::Value>) -> Vec<ManifestInputLock> {
    let Some(arr) = v.and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .map(|entry| {
            let mut nodes = BTreeMap::new();
            if let Some(map) = entry.get("nodes").and_then(|n| n.as_object()) {
                for (name, node) in map {
                    let parsed = FlakeInputNode {
                        kind: opt_str_field(node, "type", "kind"),
                        owner: opt_str_field(node, "owner", "owner"),
                        repo: opt_str_field(node, "repo", "repo"),
                        url: opt_str_field(node, "url", "url"),
                        rev: opt_str_field(node, "rev", "rev"),
                        nar_hash: opt_str_field(node, "nar_hash", "narHash"),
                        last_modified: node
                            .get("last_modified")
                            .or_else(|| node.get("lastModified"))
                            .and_then(|x| x.as_i64()),
                        direct: node
                            .get("direct")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false),
                    };
                    nodes.insert(name.clone(), parsed);
                }
            }
            ManifestInputLock {
                recipe: opt_str_field(entry, "recipe", "recipe"),
                flake_dir: opt_str_field(entry, "flake_dir", "flakeDir")
                    .unwrap_or_else(|| ".".to_owned()),
                lock_file: opt_str_field(entry, "lock_file", "lockFile")
                    .unwrap_or_else(|| "flake.lock".to_owned()),
                lock_sha256: opt_str_field(entry, "lock_sha256", "lockSha256"),
                nodes,
            }
        })
        .collect()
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
            let body = m.get("content").filter(|v| v.is_object()).unwrap_or(&m);
            let jobs = body
                .get("jobs")
                .or_else(|| body.get("entries"))
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|j| ManifestJobEntry {
                            attr: opt_str_field(j, "attr", "attribute")
                                .or_else(|| opt_str_field(j, "name", "name"))
                                .unwrap_or_default(),
                            system: str_field(j, "system", "system"),
                            blocked_reason: opt_str_field(j, "blocked_reason", "blockedReason"),
                            candidates: parse_manifest_candidates(j.get("candidates")),
                            alias_of: opt_str_field(j, "alias_of", "aliasOf"),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let inputs = parse_manifest_inputs(body.get("inputs"));
            let lock_sha256 = opt_str_field(body, "lock_sha256", "lockSha256")
                .or_else(|| opt_str_field(&m, "lock_sha256", "lockSha256"))
                .or_else(|| inputs.iter().find_map(|i| i.lock_sha256.clone()));
            RunManifest {
                id: str_field(&m, "id", "id"),
                lock_sha256,
                disallowed_caches: parse_string_list(
                    body.get("disallowed_caches")
                        .or_else(|| body.get("disallowedCaches")),
                    Vec::new(),
                ),
                empty_reason: opt_str_field(body, "empty_reason", "emptyReason"),
                jobs,
                inputs,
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

fn split_endpoint_parts(ep: &str) -> (String, String, Option<u16>) {
    let trimmed = ep.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new(), None);
    }
    let (proto, rest) = match trimmed.split_once("://") {
        Some((p, r)) => (p.to_owned(), r),
        None => (String::new(), trimmed),
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    if let Some((h, p)) = authority.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        return (proto, h.trim_matches(['[', ']']).to_owned(), Some(port));
    }
    (proto, authority.to_owned(), None)
}

fn parse_attempt_observation(v: serde_json::Value) -> AttemptObservation {
    let raw_endpoint = opt_str_field(&v, "endpoint", "target").unwrap_or_default();
    let (ep_proto, ep_host, ep_port) = split_endpoint_parts(&raw_endpoint);
    let mut host = str_field(&v, "host", "hostname");
    if host.is_empty() {
        host = ep_host;
    }
    let port = v
        .get("port")
        .and_then(|n| n.as_u64())
        .map(|p| p as u16)
        .or(ep_port);
    let endpoint = if !raw_endpoint.is_empty() {
        raw_endpoint
    } else {
        match port {
            Some(p) if !host.is_empty() => format!("{host}:{p}"),
            _ => host.clone(),
        }
    };
    let protocol = opt_str_field(&v, "protocol", "proto")
        .filter(|s| !s.is_empty())
        .unwrap_or(ep_proto);
    let id = v
        .get("id")
        .and_then(|x| {
            x.as_str()
                .map(str::to_owned)
                .or_else(|| x.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_default();
    AttemptObservation {
        id,
        endpoint,
        host,
        port,
        protocol,
        kind: opt_str_field(&v, "kind", "type").unwrap_or_default(),
        authorized: v
            .get("authorized")
            .or_else(|| v.get("allowed"))
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        count: v.get("count").and_then(|n| n.as_u64()).unwrap_or(1),
        seen_at: opt_ts_field(&v, "observed_at", "seen_at")
            .or_else(|| opt_ts_field(&v, "created_at", "createdAt")),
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
    let endpoint = opt_str_field(&v, "endpoint", "endpoint");
    let cache = opt_str_field(&v, "cache", "target_cache").or_else(|| endpoint.clone());
    PinClaim {
        key: opt_str_field(&v, "key", "pin")
            .or_else(|| opt_str_field(&v, "id", "name"))
            .unwrap_or_default(),
        repo: opt_str_field(&v, "repo", "owner_repo").unwrap_or_default(),
        cache,
        endpoint,
        pin_name: opt_str_field(&v, "pin_name", "pinName")
            .or_else(|| opt_str_field(&v, "name", "name")),
        store_path: opt_str_field(&v, "store_path", "storePath"),
        updated_at: opt_ts_field(&v, "claimed_at", "updated_at")
            .or_else(|| opt_ts_field(&v, "created_at", "createdAt")),
    }
}

fn parse_publication_entry(p: &serde_json::Value) -> PublicationEntry {
    PublicationEntry {
        id: str_field(p, "id", "id"),
        job_id: str_field(p, "job_id", "jobId"),
        run_id: opt_str_field(p, "run_id", "runId"),
        repo: opt_str_field(p, "repo", "repo_name"),
        attr: opt_str_field(p, "attr", "attribute"),
        branch: opt_str_field(p, "branch", "ref"),
        target_cache: str_field(p, "target_cache", "targetCache"),
        pin_name: opt_str_field(p, "pin_name", "pinName"),
        endpoint: opt_str_field(p, "endpoint", "endpoint"),
        status: str_field(p, "status", "status"),
        attempts: p.get("attempts").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        last_error: opt_str_field(p, "last_error", "lastError"),
        next_attempt_at: opt_ts_field(p, "next_attempt_at", "nextAttemptAt"),
        created_at: opt_ts_field(p, "created_at", "createdAt"),
    }
}

fn parse_schedule_list(val: serde_json::Value) -> Vec<ScheduleEntry> {
    let arr = val
        .as_array()
        .or_else(|| val.get("schedules").and_then(|a| a.as_array()))
        .or_else(|| val.get("items").and_then(|a| a.as_array()))
        .cloned()
        .unwrap_or_default();
    arr.into_iter()
        .map(|s| ScheduleEntry {
            repo: str_field(&s, "repo", "repo_name"),
            name: str_field(&s, "name", "name"),
            cron: str_field(&s, "cron", "expr"),
            branch: opt_str_field(&s, "branch", "ref").unwrap_or_default(),
            paused: s.get("paused").and_then(|b| b.as_bool()).unwrap_or(false),
            last_run_id: opt_str_field(&s, "last_run_id", "lastRunId"),
            last_run_status: opt_str_field(&s, "last_run_status", "lastRunStatus"),
            last_run_at: opt_ts_field(&s, "last_run_at", "lastRunAt"),
            next_fire_at: opt_ts_field(&s, "next_fire_at", "next_run_at"),
        })
        .collect()
}

fn parse_provenance_list(val: serde_json::Value) -> ProvenanceList {
    let arr = val
        .as_array()
        .or_else(|| val.get("records").and_then(|a| a.as_array()))
        .or_else(|| val.get("provenance").and_then(|a| a.as_array()))
        .or_else(|| val.get("items").and_then(|a| a.as_array()))
        .cloned()
        .unwrap_or_default();
    let records: Vec<ProvenanceRecord> = arr
        .into_iter()
        .map(|p| {
            let envelope = p.get("envelope").cloned().unwrap_or_else(|| p.clone());
            ProvenanceRecord {
                id: str_field(&p, "id", "id"),
                job_id: str_field(&p, "job_id", "jobId"),
                run_id: str_field(&p, "run_id", "runId"),
                repo: str_field(&p, "repo", "repo_name"),
                out_path: opt_str_field(&p, "out_path", "output_path")
                    .or_else(|| opt_str_field(&p, "store_path", "storePath"))
                    .unwrap_or_default(),
                subject_digest: str_field(&p, "subject_digest", "subjectDigest"),
                predicate_type: str_field(&p, "predicate_type", "predicateType"),
                signer_key_id: opt_str_field(&p, "signer_key_id", "key_id"),
                bank_referrer_digest: opt_str_field(
                    &p,
                    "bank_referrer_digest",
                    "bankReferrerDigest",
                ),
                created_at: opt_ts_field(&p, "created_at", "createdAt"),
                envelope,
            }
        })
        .collect();
    let count = val
        .get("count")
        .and_then(|n| n.as_u64())
        .map(|n| n as usize)
        .unwrap_or(records.len());
    ProvenanceList {
        job_id: opt_str_field(&val, "job_id", "jobId"),
        run_id: opt_str_field(&val, "run_id", "runId"),
        count,
        records,
    }
}

fn parse_webhook_item(v: serde_json::Value) -> CastWebhookItem {
    let repo = opt_str_field(&v, "repo", "repo").or_else(|| {
        let o = opt_str_field(&v, "repo_owner", "repoOwner")?;
        let n = opt_str_field(&v, "repo_name", "repoName")?;
        if o.is_empty() || n.is_empty() {
            None
        } else {
            Some(format!("{o}/{n}"))
        }
    });
    CastWebhookItem {
        id: str_field(&v, "id", "id"),
        repo,
        url: str_field(&v, "url", "url"),
        format: opt_str_field(&v, "format", "format").unwrap_or_else(|| "generic".to_owned()),
        events: parse_string_list(v.get("events"), Vec::new()),
        has_secret: v
            .get("has_secret")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true),
        created_at: opt_ts_field(&v, "created_at", "createdAt"),
        updated_at: opt_ts_field(&v, "updated_at", "updatedAt"),
    }
}

fn parse_webhook_delivery(v: serde_json::Value) -> WebhookDeliveryItem {
    WebhookDeliveryItem {
        id: str_field(&v, "id", "id"),
        webhook_id: str_field(&v, "webhook_id", "webhookId"),
        event: str_field(&v, "event", "event"),
        status_code: v
            .get("status_code")
            .or_else(|| v.get("http_status"))
            .and_then(|n| n.as_i64())
            .map(|n| n as i32),
        response_body: opt_str_field(&v, "response_body", "responseBody"),
        attempts: v.get("attempts").and_then(|n| n.as_i64()).unwrap_or(0) as i32,
        succeeded: v
            .get("succeeded")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        error: opt_str_field(&v, "error", "last_error"),
        created_at: opt_ts_field(&v, "created_at", "createdAt"),
        delivered_at: opt_ts_field(&v, "delivered_at", "deliveredAt"),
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
        draining: v.get("draining").and_then(|b| b.as_bool()).unwrap_or(false),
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
            "/api/v1/repos/{*rest}",
            get(|Path(rest): Path<String>| async move {
                assert_eq!(rest, "team/tools/quiet/runs");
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
        assert_eq!(encoded_repo(&full).unwrap(), "user/team/lib/core");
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
        let creds: Arc<RwLock<BTreeMap<String, String>>> = Arc::new(RwLock::new(BTreeMap::new()));
        let creds_get = Arc::clone(&creds);
        let creds_put = Arc::clone(&creds);
        let creds_del = Arc::clone(&creds);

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
                "/api/v1/queues",
                get(|| async {
                    Json(json!({
                        "eval_queue": {"count": 0, "items": []},
                        "build_queue": {
                            "count": 2,
                            "queued": 1,
                            "building": 1,
                            "items": [
                                {"id": "j-pub", "run_id": "r-pub", "repo": "open/team/lib/demo", "attr": "checks.x86_64-linux.ok", "system": "x86_64-linux", "status": "building"},
                                {"id": "j-priv", "run_id": "r-priv", "repo": "sec/vault", "attr": "checks.x86_64-linux.sec", "system": "x86_64-linux", "status": "queued"}
                            ]
                        },
                        "publish_queue": {"count": 0, "pending": 0, "failed": 0, "items": []},
                        "builders": []
                    }))
                }),
            )
            .route(
                "/api/v1/repos/{*rest}",
                get(|Path(rest): Path<String>| async move {
                    assert_eq!(rest, "open/team/lib/demo/runs");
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
            .route(
                "/api/v1/jobs/j-pub",
                get(|| async {
                    Json(json!({"id": "j-pub", "run_id": "r-pub", "attr": "checks.x86_64-linux.ok", "system": "x86_64-linux", "status": "building"}))
                }),
            )
            .route(
                "/api/v1/jobs/j-priv",
                get(|| async {
                    Json(json!({"id": "j-priv", "run_id": "r-priv", "attr": "checks.x86_64-linux.sec", "system": "x86_64-linux", "status": "succeeded"}))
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
                "/api/v1/daemon/credentials",
                get(move || {
                    let store = Arc::clone(&creds_get);
                    async move {
                        let map = store.read().unwrap();
                        let items: Vec<_> = ["bank-token", "pin-token"]
                            .iter()
                            .map(|name| {
                                json!({
                                    "name": name,
                                    "configured": map.contains_key(*name),
                                    "updated_at": 1_700_000_000i64
                                })
                            })
                            .collect();
                        Json(serde_json::Value::Array(items))
                    }
                }),
            )
            .route(
                "/api/v1/daemon/credentials/{name}",
                put(move |Path(name): Path<String>, Json(body): Json<serde_json::Value>| {
                    let store = Arc::clone(&creds_put);
                    async move {
                        if let Some(v) = body.get("value").and_then(|x| x.as_str()) {
                            store.write().unwrap().insert(name, v.to_owned());
                        }
                        Json(json!({"ok": true}))
                    }
                })
                .delete(move |Path(name): Path<String>| {
                    let store = Arc::clone(&creds_del);
                    async move {
                        store.write().unwrap().remove(&name);
                        StatusCode::NO_CONTENT
                    }
                }),
            )
            .route(
                "/readyz",
                get(|| async { Json(json!({"status": "ok", "version": "0.2.0"})) }),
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
                }),
            )
            .route(
                "/api/v1/builders/worker-1",
                patch(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&cap_bld_clone);
                    async move {
                        *cap.write().unwrap() = Some(body);
                        Json(json!({"ok": true}))
                    }
                }),
            )
            .route("/api/v1/systems", get(|| async { Json(json!([])) }));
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

    #[tokio::test]
    async fn protocol_alignment_covers_cast_phase_1_to_5_contracts() {
        let feed_queries: Arc<RwLock<Vec<String>>> = Arc::new(RwLock::new(Vec::new()));
        let feed_q_clone = Arc::clone(&feed_queries);
        let system_body: Arc<RwLock<Option<serde_json::Value>>> = Arc::new(RwLock::new(None));
        let sys_body_clone = Arc::clone(&system_body);
        let system_deleted: Arc<RwLock<bool>> = Arc::new(RwLock::new(false));
        let sys_del_clone = Arc::clone(&system_deleted);
        let repo_patch: Arc<RwLock<Option<(String, serde_json::Value)>>> =
            Arc::new(RwLock::new(None));
        let repo_patch_clone = Arc::clone(&repo_patch);
        let log_queries: Arc<RwLock<Vec<String>>> = Arc::new(RwLock::new(Vec::new()));
        let log_q_clone = Arc::clone(&log_queries);
        let cancel_all_called: Arc<RwLock<bool>> = Arc::new(RwLock::new(false));
        let cancel_all_clone = Arc::clone(&cancel_all_called);

        let upstream = Router::new()
            .route(
                "/api/v1/feed",
                get(move |axum::extract::RawQuery(raw_q): axum::extract::RawQuery| {
                    let qlog = Arc::clone(&feed_q_clone);
                    async move {
                        qlog.write().unwrap().push(raw_q.unwrap_or_default());
                        Json(json!({
                            "events": [{"seq": 1, "kind": "run.updated", "payload": {}}],
                            "cursor": 1
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/attempts/att-1/observations",
                get(|| async {
                    Json(json!({
                        "records": [{
                            "id": 7,
                            "attempt_id": "att-1",
                            "sequence": 1,
                            "observed_at": 1_700_000_123i64,
                            "kind": "substituter",
                            "endpoint": "https://cache.nixos.org:443",
                            "authorized": true
                        }],
                        "next_after": 2
                    }))
                }),
            )
            .route(
                "/api/v1/runs/r-1/manifests",
                get(|| async {
                    Json(json!([{
                        "id": "m-1",
                        "run_id": "r-1",
                        "created_at": 1_700_000_000i64,
                        "content": {
                            "schema_version": 2,
                            "inputs": [{
                                "recipe": "default",
                                "flake_dir": ".",
                                "lock_file": "flake.lock",
                                "lock_sha256": "deadbeef1234",
                                "nodes": {
                                    "nixpkgs": {
                                        "type": "github",
                                        "owner": "NixOS",
                                        "repo": "nixpkgs",
                                        "rev": "abcdef123456",
                                        "direct": true
                                    }
                                }
                            }],
                            "jobs": [{
                                "attribute": "checks.x86_64-linux.test",
                                "system": "x86_64-linux",
                                "candidates": [{"name": "bank-main", "endpoint": "https://bank.local"}]
                            }],
                            "disallowed_caches": ["https://rogue.invalid"],
                            "empty_reason": null
                        }
                    }]))
                }),
            )
            .route(
                "/api/v1/runs/r-1",
                get(|| async {
                    Json(json!({
                        "id": "r-1",
                        "run_number": 99,
                        "parent_run_id": "r-0",
                        "attempt": 2,
                        "repo_id": "repo-1",
                        "branch": "main",
                        "status": "succeeded"
                    }))
                }),
            )
            .route(
                "/api/v1/runs/r-1/jobs",
                get(|| async {
                    Json(json!([{
                        "id": "j-current",
                        "run_id": "r-1",
                        "attr": "packages.x86_64-linux.app",
                        "system": "x86_64-linux",
                        "status": "succeeded",
                        "reused_from": {
                            "id": "j-current",
                            "source_run_id": "r-origin",
                            "source_job_id": "j-origin",
                            "source_log_id": "l-origin"
                        }
                    }]))
                }),
            )
            .route(
                "/api/v1/jobs/j-current",
                get(|| async {
                    Json(json!({
                        "id": "j-current",
                        "run_id": "r-1",
                        "attr": "packages.x86_64-linux.app",
                        "system": "x86_64-linux",
                        "status": "succeeded"
                    }))
                }),
            )
            .route(
                "/api/v1/jobs/j-current/attempts",
                get(|| async {
                    Json(json!([{
                        "id": "att-1",
                        "ordinal": 1,
                        "status": "succeeded"
                    }]))
                }),
            )
            .route(
                "/api/v1/jobs/j-current/log",
                get(move |axum::extract::RawQuery(raw_q): axum::extract::RawQuery| {
                    let qlog = Arc::clone(&log_q_clone);
                    async move {
                        let q = raw_q.unwrap_or_default();
                        qlog.write().unwrap().push(q.clone());
                        if q.contains("q=") {
                            (
                                StatusCode::OK,
                                [(header::CONTENT_TYPE, "application/json")],
                                json!({
                                    "query": "error",
                                    "total_matches": 1,
                                    "offset": 0,
                                    "limit": 100,
                                    "matches": [{"line": 42, "timestamp": "2026-01-01T00:00:00Z", "text": "error: failed"}]
                                })
                                .to_string(),
                            )
                        } else {
                            (
                                StatusCode::OK,
                                [(header::CONTENT_TYPE, "text/plain")],
                                "2026-01-01T00:00:00Z build ok\n".to_owned(),
                            )
                        }
                    }
                }),
            )
            .route(
                "/api/v1/builders/worker-down/check",
                post(|| async {
                    Json(json!({
                        "name": "worker-down",
                        "reachable": false,
                        "checked_at": 1_700_000_000i64,
                        "error": "connection refused"
                    }))
                }),
            )
            .route(
                "/api/v1/pins",
                get(|| async {
                    Json(json!([{
                        "key": "pin-key-1",
                        "name": "app-x86_64",
                        "endpoint": "https://bank.local",
                        "repo": "org/team/app",
                        "claimed_at": 1_700_000_000i64
                    }]))
                }),
            )
            .route(
                "/api/v1/systems/x86_64-linux",
                put(move |Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&sys_body_clone);
                    async move {
                        *cap.write().unwrap() = Some(body);
                        Json(json!({"ok": true}))
                    }
                })
                .delete(move || {
                    let del = Arc::clone(&sys_del_clone);
                    async move {
                        *del.write().unwrap() = true;
                        StatusCode::NO_CONTENT
                    }
                }),
            )
            .route(
                "/api/v1/repos",
                get(|| async {
                    Json(json!([{
                        "id": "repo-1",
                        "owner": "org/team",
                        "name": "app",
                        "enabled": true,
                        "private": false,
                        "forge": "forgejo"
                    }]))
                }),
            )
            .route(
                "/api/v1/repos/{*rest}",
                patch(move |Path(rest): Path<String>, Json(body): Json<serde_json::Value>| {
                    let cap = Arc::clone(&repo_patch_clone);
                    async move {
                        *cap.write().unwrap() = Some((rest, body));
                        Json(json!({
                            "id": "repo-1",
                            "owner": "org/team",
                            "name": "app",
                            "default_branch": "release",
                            "poll_interval": 120,
                            "private": true,
                            "enabled": true
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/runs/cancel-all",
                post(move || {
                    let flag = Arc::clone(&cancel_all_clone);
                    async move {
                        *flag.write().unwrap() = true;
                        Json(json!({"cancelled": 3, "run_ids": ["r1", "r2", "r3"]}))
                    }
                }),
            )
            .route(
                "/api/v1/runs",
                get(|| async { Json(json!([])) }),
            )
            .route(
                "/readyz",
                get(|| async { Json(json!({"status": "ok", "version": "0.5.0"})) }),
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

        // 1. Feed uses ?after= instead of ?since= on cursor advance
        let mut feed_resp = client
            .get(format!("{bff_url}/bff/v1/cast/feed/stream"))
            .send()
            .await
            .unwrap();
        assert_eq!(feed_resp.status(), StatusCode::OK);
        let _ = tokio::time::timeout(Duration::from_secs(2), feed_resp.chunk()).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), feed_resp.chunk()).await;
        drop(feed_resp);
        let fqs = feed_queries.read().unwrap().clone();
        assert!(fqs.iter().all(|q| !q.contains("since=")));
        assert!(fqs.iter().any(|q| q.contains("after=1")));

        // 2. Observations parses {"records": [...], "next_after": ...}
        let obs: Vec<AttemptObservation> = client
            .get(format!(
                "{bff_url}/bff/v1/cast/attempts/att-1/observations?job_id=j-current"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(obs.len(), 1);
        assert_eq!(obs[0].host, "cache.nixos.org");
        assert_eq!(obs[0].port, Some(443));
        assert_eq!(obs[0].protocol, "https");
        assert!(obs[0].authorized);

        // 3. Manifests unwraps row.content.{jobs, inputs, disallowed_caches}
        let manifests: Vec<RunManifest> = client
            .get(format!("{bff_url}/bff/v1/cast/runs/r-1/manifests"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(manifests.len(), 1);
        assert_eq!(manifests[0].lock_sha256.as_deref(), Some("deadbeef1234"));
        assert_eq!(manifests[0].jobs.len(), 1);
        assert_eq!(manifests[0].jobs[0].candidates, vec!["bank-main"]);
        assert_eq!(manifests[0].inputs.len(), 1);
        assert!(manifests[0].inputs[0].nodes.contains_key("nixpkgs"));
        assert_eq!(
            manifests[0].disallowed_caches,
            vec!["https://rogue.invalid"]
        );

        // 4. Run detail parses run_number, parent_run_id, attempt, and reused_from.source_*
        let detail: RunDetail = client
            .get(format!("{bff_url}/bff/v1/cast/runs/r-1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(detail.run.number, Some(99));
        assert_eq!(detail.run.parent_run_id.as_deref(), Some("r-0"));
        assert_eq!(detail.run.attempt, 2);
        assert_eq!(
            detail.jobs[0].reused_from,
            Some(ReusedFrom {
                run_id: Some("r-origin".to_owned()),
                job_id: Some("j-origin".to_owned()),
                log_id: Some("l-origin".to_owned()),
            })
        );

        // 5. Builder check inspects {"reachable": false, "error": ...}
        let check: ActionResult = client
            .post(format!("{bff_url}/bff/v1/cast/builders/worker-down/check"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!check.ok);
        assert!(check.message.contains("connection refused"));

        // 6. Pins maps name, endpoint, repo, claimed_at
        let pins: Vec<PinClaim> = client
            .get(format!("{bff_url}/bff/v1/cast/pins"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].pin_name.as_deref(), Some("app-x86_64"));
        assert_eq!(pins[0].endpoint.as_deref(), Some("https://bank.local"));
        assert_eq!(pins[0].cache.as_deref(), Some("https://bank.local"));
        assert_eq!(pins[0].repo, "org/team/app");
        assert!(pins[0].updated_at.is_some());

        // 7. Systems sends clean {"builder": ...} only, and DELETE unassigns
        let sys_put = client
            .put(format!("{bff_url}/bff/v1/cast/systems/x86_64-linux"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .json(&json!({"builder_name": "worker-1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(sys_put.status(), StatusCode::OK);
        let sent_sys = system_body.read().unwrap().clone().unwrap();
        assert_eq!(sent_sys, json!({"builder": "worker-1"}));

        let sys_del = client
            .delete(format!("{bff_url}/bff/v1/cast/systems/x86_64-linux"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap();
        assert_eq!(sys_del.status(), StatusCode::OK);
        assert!(*system_deleted.read().unwrap());

        // 8. Nested repo PATCH forwards org/team/app cleanly without %2F
        let patch_resp = client
            .patch(format!("{bff_url}/bff/v1/cast/repos/org/team/app"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .json(&json!({"default_branch": "release", "poll_interval": 120, "private": true}))
            .send()
            .await
            .unwrap();
        assert_eq!(patch_resp.status(), StatusCode::OK);
        let (patched_path, patched_body) = repo_patch.read().unwrap().clone().unwrap();
        assert_eq!(patched_path, "org/team/app");
        assert_eq!(patched_body["default_branch"], "release");

        // 9. Cancel-all calls POST /api/v1/runs/cancel-all directly
        let cancel_resp: ActionResult = client
            .post(format!("{bff_url}/bff/v1/cast/runs/cancel-all"))
            .header("x-user", "bob")
            .header("x-roles", "cast_admin")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(cancel_resp.ok);
        assert!(*cancel_all_called.read().unwrap());

        // 10. Log proxy passes tail=2000&timestamps=true and supports ?q= search
        let log_resp = client
            .get(format!("{bff_url}/bff/v1/cast/jobs/j-current/log"))
            .send()
            .await
            .unwrap();
        assert_eq!(log_resp.status(), StatusCode::OK);
        let search_resp: LogSearchResponse = client
            .get(format!("{bff_url}/bff/v1/cast/jobs/j-current/log?q=error"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(search_resp.total_matches, 1);
        let lqs = log_queries.read().unwrap().clone();
        assert!(
            lqs.iter()
                .any(|q| q.contains("tail=2000") && q.contains("timestamps=true"))
        );
        assert!(lqs.iter().any(|q| q.contains("q=error")));
    }
}

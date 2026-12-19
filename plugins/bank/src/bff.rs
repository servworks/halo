//! BFF plugin & pooled HTTP client backed by `bank`'s `/api/v1/*` HTTP control plane.

pub use crate::bff_ext::legacy_sqlite::{
    init_pins_db, read_bank_caches_and_storage, read_bank_paths, read_bank_tokens,
};
use crate::bff_ext::{
    encode_path_segments, extract_nix_hash, filter_public_caches_in_analytics, is_pruned_cache,
    is_valid_hex64, is_valid_nix_hash, parse_artifact_value, parse_cache_summary, parse_gc_run,
    parse_object_detail, parse_object_item, parse_oci_attestations, parse_prometheus_metrics,
    parse_token_item, parse_upstream_item, validate_oci_ref, validate_oci_repo_slug,
    validate_rel_path,
};
use crate::protocol::{
    ArtifactEntry, BankMetricsSnapshot, BankOverview, BankSshKeyItem, BulkDeletePathsReq,
    BulkDeletePinsReq, CacheConfigInfo, CacheRetentionConfig, CacheStorageOverview, CacheSummary,
    CacheUpstreamItem, CreateBankSshKeyReq, CreateBankTokenReq, CreateCacheReq, CreateUpstreamReq,
    CreatedBankToken, GcRunEntry, GlobalPathHit, IssuedToken, LfsCacheListing, LfsObjectEntry,
    LfsOverview, OciCacheListing, OciManifestEntry, OciManifestInspect, OciReferrerItem,
    OciRepoDetail, OciRepoSummary, PatchArtifactReq, PathListResult, PathRetentionState, PinEntry,
    PinTokenStatus, PrewarmUpstreamReq, PrunePreviewResult, PruneReq, PruneSamplePath, PutPinReq,
    PutReleaseRefReq, ReleaseAsset, ReleaseChannelRef, ReleaseRepoView, ReleaseVersionSummary,
    RevokeJtiReq, RotateBankTokenReq, SYSTEMS, StorageAnalytics, StorePathDetail, StorePathItem,
    TopPathEntry, UpdateCacheReq, UpdateUpstreamReq,
};
use crate::state::validate_validity;
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Multipart, Path as AxumPath, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
};
use futures_util::stream::{self, StreamExt};
use halo_core::format::{
    parse_iso_to_epoch, split_store_path, validate_cache_name, validate_pin_name,
    validate_store_path,
};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    check_readyz, env_cred_or_path, env_path, env_str, fetch_readyz, proxy_add_ssh_key_body,
    proxy_delete_ssh_key, proxy_list_ssh_keys_with_query, send_json_with_token,
    send_text_with_token,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem, UiError,
    routes::encode_segment,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct BankPluginConfig {
    pub url: String,
    pub host: Option<String>,
    pub token_file: Option<PathBuf>,
    pub server_db: Option<PathBuf>,
    pub ui_db: Option<PathBuf>,
    pub admin_bin: String,
    pub gc_cmd: Option<String>,
    pub server_config: Option<PathBuf>,
    pub pins_db: Option<PathBuf>,
    pub legacy_pins_json: Option<PathBuf>,
    pub pin_token: Option<String>,
    pub pin_token_file: Option<PathBuf>,
}

impl Default for BankPluginConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8081".to_owned(),
            host: None,
            token_file: None,
            server_db: None,
            ui_db: None,
            admin_bin: "bank".to_owned(),
            gc_cmd: None,
            server_config: None,
            pins_db: None,
            legacy_pins_json: None,
            pin_token: None,
            pin_token_file: None,
        }
    }
}

impl BankPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = env_str("BANK_URL").or_else(|| env_str("CACHE_API")) {
            cfg.url = v;
        }
        cfg.host = env_str("BANK_HOST");
        cfg.token_file = env_cred_or_path("BANK_TOKEN_FILE", "bank-token");
        cfg.server_db = env_path("BANK_SQLITE_PATH")
            .or_else(|| env_path("BANK_DB_PATH"))
            .or_else(|| env_path("ATTICD_DB_PATH"))
            .or_else(|| env_path("CACHE_DB"));
        cfg.ui_db = env_path("BANK_UI_DB").or_else(|| env_path("CACHE_UI_DB"));
        if let Some(v) = env_str("BANK_BIN") {
            cfg.admin_bin = v;
        }
        cfg.gc_cmd = env_str("CACHE_GC").or_else(|| env_str("BANK_GC_CMD"));
        cfg.server_config = env_path("BANK_CONFIG");
        cfg.pins_db = env_path("BANK_PINS_DB");
        cfg.legacy_pins_json = env_path("BANK_PINS_JSON")
            .or_else(|| env_path("CACHE_PINS_FILE"))
            .or_else(|| env_path("BANK_LEGACY_PINS_JSON"));
        cfg.pin_token = env_str("CACHE_PIN_TOKEN").or_else(|| env_str("BANK_PIN_TOKEN"));
        cfg.pin_token_file = env_cred_or_path("BANK_PIN_TOKEN_FILE", "pin-token");
        cfg
    }
}

pub struct BankPlugin {
    config: BankPluginConfig,
    http: reqwest::Client,
    token: TokenFileLoader,
}

impl BankPlugin {
    pub fn new(config: BankPluginConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let token = TokenFileLoader::new(config.token_file.clone());
        Self {
            config,
            http,
            token,
        }
    }

    pub fn from_env() -> Self {
        Self::new(BankPluginConfig::from_env())
    }

    pub fn config(&self) -> &BankPluginConfig {
        &self.config
    }

    pub fn backend(&self, http: reqwest::Client, cache: BffCache) -> BankBackend {
        BankBackend::new(
            http,
            self.config.url.clone(),
            self.config.host.clone(),
            TokenFileLoader::new(self.config.token_file.clone()),
            self.config.server_db.clone(),
            self.config.admin_bin.clone(),
            self.config.server_config.clone(),
            self.config.pins_db.clone(),
            self.config.legacy_pins_json.clone(),
            self.config.pin_token.clone(),
            TokenFileLoader::new(self.config.pin_token_file.clone()),
            cache,
        )
        .with_ui_db(self.config.ui_db.clone())
        .with_gc_cmd(self.config.gc_cmd.clone())
    }

    fn extra_headers(&self) -> Vec<(&str, &str)> {
        match &self.config.host {
            Some(h) => vec![("host", h.as_str())],
            None => Vec::new(),
        }
    }
}

struct BankRouteState {
    host: Arc<BffHost>,
    backend: Arc<BankBackend>,
}

impl HaloBffPlugin for BankPlugin {
    fn id(&self) -> &'static str {
        "bank"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let backend = Arc::new(self.backend(host.http.clone(), host.cache.clone()));
        let state = Arc::new(BankRouteState { host, backend });
        Ok(Router::new()
            .route("/-/pins", get(bank_export_cachix_pins))
            .route("/-/pins/{name}", put(bank_put_cachix_pin))
            .route("/bff/v1/bank/overview", get(bank_overview))
            .route("/bff/v1/bank/search", get(bank_search_paths))
            .route(
                "/bff/v1/bank/caches",
                get(bank_list_caches).post(bank_create_cache),
            )
            .route(
                "/bff/v1/bank/caches/{cache}",
                patch(bank_update_cache).delete(bank_delete_cache),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/restore",
                post(bank_restore_cache),
            )
            .route("/bff/v1/bank/caches/{cache}/stats", get(bank_cache_stats))
            .route(
                "/bff/v1/bank/caches/{cache}/config",
                get(bank_get_cache_config),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/paths",
                get(bank_paths).delete(bank_delete_path),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/paths/bulk-delete",
                post(bank_bulk_delete_paths),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/path-detail",
                get(bank_path_detail),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/narinfo/{hash}",
                get(bank_download_narinfo),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/nar/{hash}",
                get(bank_download_nar),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/nar-ls/{hash}",
                get(bank_nar_ls),
            )
            .route("/bff/v1/bank/caches/{cache}/oci", get(bank_list_oci))
            .route(
                "/bff/v1/bank/caches/{cache}/oci/manifest",
                get(bank_inspect_oci_manifest).delete(bank_delete_oci_manifest),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/artifacts",
                get(bank_list_cache_artifacts)
                    .patch(bank_patch_cache_artifact)
                    .delete(bank_delete_cache_artifact),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/artifacts/upload",
                post(bank_upload_cache_artifact),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/files/{*path}",
                get(bank_download_file),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/releases",
                get(bank_list_releases),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/releases/ref",
                put(bank_put_release_ref).delete(bank_delete_release_ref),
            )
            .route("/bff/v1/bank/caches/{cache}/lfs", get(bank_list_lfs))
            .route(
                "/bff/v1/bank/caches/{cache}/lfs/download",
                get(bank_download_lfs),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/lfs/object",
                delete(bank_delete_lfs_object),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/upstreams",
                get(bank_list_upstreams).post(bank_create_upstream),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/upstreams/{id}",
                patch(bank_update_upstream).delete(bank_delete_upstream),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/upstreams/{id}/prewarm",
                post(bank_prewarm_upstream),
            )
            .route("/bff/v1/bank/pins", put(bank_put_pin))
            .route("/bff/v1/bank/pins/bulk-delete", post(bank_bulk_delete_pins))
            .route("/bff/v1/bank/pins/{name}", delete(bank_delete_global_pin))
            .route("/bff/v1/bank/pins/{cache}/{name}", delete(bank_delete_pin))
            .route(
                "/bff/v1/bank/tokens",
                get(bank_list_tokens).post(bank_create_token),
            )
            .route(
                "/bff/v1/bank/tokens/revoke-jti",
                post(bank_revoke_external_jti),
            )
            .route("/bff/v1/bank/tokens/{id}", delete(bank_revoke_token))
            .route("/bff/v1/bank/tokens/{id}/rotate", post(bank_rotate_token))
            .route("/bff/v1/bank/pin-token", get(bank_get_pin_token))
            .route("/bff/v1/bank/pin-token/reveal", post(bank_reveal_pin_token))
            .route("/bff/v1/bank/clean", post(bank_clean))
            .route("/bff/v1/bank/clean/preview", post(bank_clean_preview))
            .route("/bff/v1/bank/gc", post(bank_trigger_gc))
            .route("/bff/v1/bank/gc/preview", post(bank_preview_gc))
            .route("/bff/v1/bank/gc/runs", get(bank_list_gc_runs))
            .route("/bff/v1/bank/gc-all", post(bank_gc_all))
            .route(
                "/bff/v1/bank/ssh-keys",
                get(bank_list_ssh_keys).post(bank_add_ssh_key),
            )
            .route("/bff/v1/bank/ssh-keys/{id}", delete(bank_delete_ssh_key))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        Box::pin(async move {
            let url = format!("{}/readyz", self.config.url.trim_end_matches('/'));
            let status = check_readyz(&self.http, &url).await;
            ("bank".to_owned(), status)
        })
    }

    fn list_ssh_keys(&self, id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(async move {
            let hdrs = self.extra_headers();
            let query = if id.is_admin_for("bank") {
                Some("subject=all".to_owned())
            } else {
                id.user
                    .as_deref()
                    .map(|u| format!("subject={}", encode_segment(u)))
            };
            proxy_list_ssh_keys_with_query(
                &self.http,
                &self.token,
                &self.config.url,
                query.as_deref(),
                &hdrs,
            )
            .await
        }))
    }

    fn add_ssh_key(
        &self,
        _id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            let hdrs = self.extra_headers();
            let body = serde_json::json!({
                "name": req.title,
                "public_key": req.public_key,
            });
            proxy_add_ssh_key_body(
                &self.http,
                &self.token,
                &self.config.url,
                &req.title,
                &req.public_key,
                &body,
                &hdrs,
            )
            .await
        }))
    }

    fn delete_ssh_key(
        &self,
        _id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        Some(Box::pin(async move {
            let hdrs = self.extra_headers();
            proxy_delete_ssh_key(&self.http, &self.token, &self.config.url, &key_id, &hdrs).await?;
            Ok(ActionResult {
                ok: true,
                message: "SSH key removed".to_owned(),
                redirect: None,
            })
        }))
    }
}

async fn require_cache_read(
    state: &BankRouteState,
    headers: &HeaderMap,
    cache: &str,
) -> BffResult<bool> {
    if !validate_cache_name(cache) {
        return Err(BffError::bad_request("invalid cache name"));
    }
    let is_admin = state.host.identity(headers).is_admin_for("bank");
    let ov = state.backend.overview().await?;
    let is_public = ov
        .caches
        .iter()
        .find(|c| c.name == cache)
        .is_some_and(|c| c.is_public);
    if !is_admin && !is_public {
        let _ = state.host.require_admin(headers, "bank")?;
    }
    Ok(is_public)
}

async fn bank_overview(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<BankOverview>> {
    let is_admin = state.host.identity(&headers).is_admin_for("bank");
    let mut ov = state.backend.overview().await?;
    if !is_admin {
        ov.caches.retain(|c| c.is_public);
        let public_names: HashSet<String> = ov.caches.iter().map(|c| c.name.clone()).collect();
        for p in &mut ov.pins {
            if p.caches.is_empty() && !p.cache.is_empty() {
                p.caches.push(p.cache.clone());
            }
            p.caches.retain(|c| public_names.contains(c));
            p.cache = p.caches.first().cloned().unwrap_or_default();
        }
        ov.pins.retain(|p| !p.caches.is_empty());
        ov.artifacts
            .retain(|a| public_names.contains(a.cache.as_str()));
        ov.oci_repos
            .retain(|r| public_names.contains(r.cache.as_str()));
        filter_public_caches_in_analytics(&mut ov.analytics, &public_names);
        ov.metrics = None;
    }
    Ok(Json(ov))
}

#[derive(Deserialize)]
struct ListCachesQuery {
    #[serde(default)]
    include_deleted: Option<bool>,
}

async fn bank_list_caches(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Query(q): Query<ListCachesQuery>,
) -> BffResult<Json<Vec<CacheSummary>>> {
    let include_deleted = q.include_deleted.unwrap_or(false);
    let is_admin = state.host.identity(&headers).is_admin_for("bank");
    if include_deleted && !is_admin {
        let _ = state.host.require_admin(&headers, "bank")?;
    }
    let mut caches = state.backend.list_caches(include_deleted).await?;
    if !is_admin {
        caches.retain(|c| c.is_public && c.deleted_at.is_none());
    }
    Ok(Json(caches))
}

async fn bank_restore_cache(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.restore_cache(&cache).await?))
}

async fn bank_cache_stats(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<serde_json::Value>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.get_cache_stats(&cache).await?))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn bank_search_paths(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> BffResult<Json<Vec<GlobalPathHit>>> {
    let is_admin = state.host.identity(&headers).is_admin_for("bank");
    Ok(Json(state.backend.search_paths(&q.q, is_admin).await))
}

#[derive(Deserialize)]
struct BankPathsQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    system: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default = "default_page")]
    page: usize,
}

const fn default_page() -> usize {
    1
}

async fn bank_paths(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<BankPathsQuery>,
) -> BffResult<Json<PathListResult>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(
        state
            .backend
            .list_paths(
                &cache,
                q.state.as_deref(),
                q.system.as_deref(),
                q.q.as_deref(),
                q.page,
            )
            .await?,
    ))
}

#[derive(Deserialize)]
struct DeletePathQuery {
    path: String,
}

async fn bank_path_detail(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<DeletePathQuery>,
) -> BffResult<Json<StorePathDetail>> {
    let is_public = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(
        state
            .backend
            .get_path_detail(&cache, &q.path, is_public)
            .await?,
    ))
}

async fn bank_download_narinfo(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, hash)): AxumPath<(String, String)>,
) -> BffResult<Response> {
    let is_public = require_cache_read(&state, &headers, &cache).await?;
    let clean = hash.strip_suffix(".narinfo").unwrap_or(&hash);
    if !is_valid_nix_hash(clean) {
        return Err(BffError::bad_request("invalid store path hash"));
    }
    let url = format!(
        "{}/{}/{clean}.narinfo",
        state.backend.base_url,
        encode_segment(&cache)
    );
    state
        .backend
        .proxy_stream_get(&url, is_public, Some(&format!("{clean}.narinfo")))
        .await
}

async fn bank_download_nar(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, hash)): AxumPath<(String, String)>,
) -> BffResult<Response> {
    let is_public = require_cache_read(&state, &headers, &cache).await?;
    let clean = hash.strip_suffix(".nar").unwrap_or(&hash);
    if !is_valid_nix_hash(clean) {
        return Err(BffError::bad_request("invalid store path hash"));
    }
    let url = format!(
        "{}/{}/nar/{clean}.nar",
        state.backend.base_url,
        encode_segment(&cache)
    );
    state
        .backend
        .proxy_stream_get(&url, is_public, Some(&format!("{clean}.nar")))
        .await
}

async fn bank_nar_ls(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, hash)): AxumPath<(String, String)>,
) -> BffResult<Json<serde_json::Value>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.get_nar_ls(&cache, &hash).await?))
}

async fn bank_delete_path(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<DeletePathQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.delete_path(&cache, &q.path).await?))
}

async fn bank_bulk_delete_paths(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Json(req): Json<BulkDeletePathsReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(
        state.backend.bulk_delete_paths(&cache, &req.paths).await?,
    ))
}

async fn bank_create_cache(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateCacheReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.create_cache(&req).await?))
}

async fn bank_get_cache_config(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<CacheConfigInfo>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.get_cache_config(&cache).await?))
}

async fn bank_update_cache(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Json(req): Json<UpdateCacheReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.configure_cache(&cache, &req).await?))
}

async fn bank_delete_cache(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.delete_cache(&cache).await?))
}

async fn bank_bulk_delete_pins(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<BulkDeletePinsReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.bulk_delete_pins(&req.names).await?))
}

async fn bank_list_oci(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<OciCacheListing>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.list_oci(&cache).await?))
}

#[derive(Deserialize)]
struct OciManifestQuery {
    repo: String,
    #[serde(rename = "ref")]
    reference: String,
}

async fn bank_inspect_oci_manifest(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<OciManifestQuery>,
) -> BffResult<Json<OciManifestInspect>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(
        state
            .backend
            .inspect_oci_manifest(&cache, &q.repo, &q.reference)
            .await?,
    ))
}

async fn bank_delete_oci_manifest(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<OciManifestQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(
        state
            .backend
            .delete_oci_manifest(&cache, &q.repo, &q.reference)
            .await?,
    ))
}

#[derive(Deserialize)]
struct CacheArtifactsQuery {
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    offset: Option<usize>,
}

async fn bank_list_cache_artifacts(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<CacheArtifactsQuery>,
) -> BffResult<Json<Vec<ArtifactEntry>>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(
        state
            .backend
            .list_cache_artifacts(
                &cache,
                q.prefix.as_deref(),
                q.kind.as_deref(),
                q.repo.as_deref(),
                q.platform.as_deref(),
                q.limit.unwrap_or(200).min(1000),
                q.offset.unwrap_or(0),
            )
            .await?,
    ))
}

async fn bank_patch_cache_artifact(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Json(req): Json<PatchArtifactReq>,
) -> BffResult<Json<ArtifactEntry>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.patch_artifact(&cache, &req).await?))
}

async fn bank_delete_cache_artifact(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<DeletePathQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.delete_artifact(&cache, &q.path).await?))
}

async fn bank_upload_cache_artifact(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    mut multipart: Multipart,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    let mut remote_path = String::new();
    let mut file_name = String::new();
    let mut content_type: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut platform: Option<String> = None;
    let mut ttl: Option<String> = None;
    let mut immutable = false;
    let mut data: Option<Bytes> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| BffError::bad_request(format!("multipart error: {e}")))?
    {
        match field.name() {
            Some("path") => remote_path = field.text().await.unwrap_or_default().trim().to_owned(),
            Some("kind") => {
                let v = field.text().await.unwrap_or_default().trim().to_owned();
                if !v.is_empty() {
                    kind = Some(v);
                }
            }
            Some("platform") => {
                let v = field.text().await.unwrap_or_default().trim().to_owned();
                if !v.is_empty() {
                    platform = Some(v);
                }
            }
            Some("ttl") => {
                let v = field.text().await.unwrap_or_default().trim().to_owned();
                if !v.is_empty() {
                    ttl = Some(v);
                }
            }
            Some("immutable") => {
                let v = field.text().await.unwrap_or_default();
                immutable = v.trim().eq_ignore_ascii_case("true") || v.trim() == "1";
            }
            Some("file") => {
                if let Some(fname) = field.file_name() {
                    file_name = fname.to_owned();
                }
                content_type = field.content_type().map(str::to_owned);
                data = Some(
                    field
                        .bytes()
                        .await
                        .map_err(|e| BffError::bad_request(format!("upload read failed: {e}")))?,
                );
            }
            _ => {}
        }
    }

    let body = data.ok_or_else(|| BffError::bad_request("missing file field"))?;
    let target = if !remote_path.is_empty() {
        remote_path
    } else {
        file_name
    };
    Ok(Json(
        state
            .backend
            .upload_artifact(
                &cache,
                &target,
                content_type.as_deref(),
                kind.as_deref(),
                platform.as_deref(),
                ttl.as_deref(),
                immutable,
                body,
            )
            .await?,
    ))
}

async fn bank_download_file(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, raw_path)): AxumPath<(String, String)>,
) -> BffResult<Response> {
    let is_public = require_cache_read(&state, &headers, &cache).await?;
    let path = raw_path.trim_start_matches('/');
    if !validate_rel_path(path) {
        return Err(BffError::bad_request("invalid artifact path"));
    }
    let url = format!(
        "{}/{}/files/{}",
        state.backend.base_url,
        encode_segment(&cache),
        encode_path_segments(path)
    );
    let fname = path.rsplit('/').next();
    state.backend.proxy_stream_get(&url, is_public, fname).await
}

async fn bank_list_releases(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<Vec<ReleaseRepoView>>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.list_cache_releases(&cache).await?))
}

async fn bank_put_release_ref(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Json(req): Json<PutReleaseRefReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.put_release_ref(&cache, &req).await?))
}

#[derive(Deserialize)]
struct DeleteReleaseRefQuery {
    repo: String,
    channel: String,
}

async fn bank_delete_release_ref(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<DeleteReleaseRefQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(
        state
            .backend
            .delete_release_ref(&cache, &q.repo, &q.channel)
            .await?,
    ))
}

async fn bank_list_lfs(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<LfsCacheListing>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.list_cache_lfs(&cache).await?))
}

#[derive(Deserialize)]
struct LfsDownloadQuery {
    repo: String,
    oid: String,
}

async fn bank_download_lfs(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<LfsDownloadQuery>,
) -> BffResult<Response> {
    let is_public = require_cache_read(&state, &headers, &cache).await?;
    if !validate_rel_path(&q.repo) || !q.repo.contains('/') || !is_valid_hex64(&q.oid) {
        return Err(BffError::bad_request("invalid LFS repo or oid"));
    }
    let url = format!(
        "{}/{}/lfs/{}/objects/{}",
        state.backend.base_url,
        encode_segment(&cache),
        encode_path_segments(&q.repo),
        q.oid
    );
    state
        .backend
        .proxy_stream_get(&url, is_public, Some(&q.oid))
        .await
}

async fn bank_delete_lfs_object(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Query(q): Query<LfsDownloadQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(
        state
            .backend
            .delete_lfs_object(&cache, &q.repo, &q.oid)
            .await?,
    ))
}

async fn bank_list_upstreams(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<Vec<CacheUpstreamItem>>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.list_upstreams(&cache).await?))
}

async fn bank_create_upstream(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
    Json(req): Json<CreateUpstreamReq>,
) -> BffResult<Json<CacheUpstreamItem>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.create_upstream(&cache, &req).await?))
}

async fn bank_update_upstream(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, id)): AxumPath<(String, i64)>,
    Json(req): Json<UpdateUpstreamReq>,
) -> BffResult<Json<CacheUpstreamItem>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.update_upstream(&cache, id, &req).await?))
}

async fn bank_delete_upstream(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, id)): AxumPath<(String, i64)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.delete_upstream(&cache, id).await?))
}

async fn bank_prewarm_upstream(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, id)): AxumPath<(String, i64)>,
    Json(req): Json<PrewarmUpstreamReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(
        state.backend.prewarm_upstream(&cache, id, &req).await?,
    ))
}

async fn bank_revoke_external_jti(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RevokeJtiReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.revoke_external_jti(&req).await?))
}

async fn bank_clean_preview(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Query(q): Query<CleanQuery>,
) -> BffResult<Json<PrunePreviewResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.preview_prune(q.cache.as_deref()).await?))
}

async fn bank_list_ssh_keys(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<BankSshKeyItem>>> {
    let id = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.list_bank_ssh_keys(&id).await?))
}

async fn bank_add_ssh_key(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBankSshKeyReq>,
) -> BffResult<Json<BankSshKeyItem>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.add_bank_ssh_key(&req).await?))
}

async fn bank_delete_ssh_key(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(key_id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    state.backend.delete_ssh_key(&key_id).await?;
    Ok(Json(ActionResult {
        ok: true,
        message: "SSH key removed".to_owned(),
        redirect: None,
    }))
}

async fn bank_put_pin(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PutPinReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(
        state
            .backend
            .put_pin(&req, id.user.as_deref().unwrap_or("unknown"))
            .await?,
    ))
}

async fn bank_delete_pin(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath((cache, name)): AxumPath<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.delete_pin(Some(&cache), &name).await?))
}

async fn bank_delete_global_pin(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.delete_pin(None, &name).await?))
}

#[derive(Deserialize)]
struct TokensQuery {
    #[serde(default)]
    cache: Option<String>,
}

async fn bank_list_tokens(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Query(q): Query<TokensQuery>,
) -> BffResult<Json<Vec<IssuedToken>>> {
    let _ = state.host.require_admin(&headers, "bank")?;
    Ok(Json(state.backend.list_tokens(q.cache.as_deref()).await?))
}

async fn bank_create_token(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBankTokenReq>,
) -> BffResult<Json<CreatedBankToken>> {
    let id = state.host.require_admin_mutation(&headers, "bank")?;
    let actor = id.user.as_deref().unwrap_or("admin");
    Ok(Json(state.backend.create_token(&req, actor).await?))
}

async fn bank_revoke_token(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.revoke_token(&id).await?))
}

async fn bank_rotate_token(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> BffResult<Json<CreatedBankToken>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    let req = if body.is_empty() {
        RotateBankTokenReq::default()
    } else {
        serde_json::from_slice::<RotateBankTokenReq>(&body).unwrap_or_default()
    };
    Ok(Json(state.backend.rotate_token(&id, &req).await?))
}

async fn bank_get_pin_token(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<PinTokenStatus>> {
    let _ = state.host.require_admin(&headers, "bank")?;
    Ok(Json(state.backend.pin_token_status(false)))
}

async fn bank_reveal_pin_token(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<PinTokenStatus>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.pin_token_status(true)))
}

#[derive(Deserialize)]
struct CleanQuery {
    #[serde(default)]
    cache: Option<String>,
}

async fn bank_clean(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Query(q): Query<CleanQuery>,
    body: Bytes,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    let cache = q.cache.or_else(|| {
        if body.is_empty() {
            None
        } else {
            serde_json::from_slice::<PruneReq>(&body)
                .ok()
                .and_then(|r| r.cache)
        }
    });
    let removed = state.backend.prune_unpinned(cache.as_deref()).await?;
    Ok(Json(ActionResult {
        ok: true,
        message: format!("pruned {removed} unpinned build(s)"),
        redirect: None,
    }))
}

async fn bank_trigger_gc(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.trigger_gc().await?))
}

async fn bank_preview_gc(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<GcRunEntry>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.preview_gc(None).await?))
}

async fn bank_list_gc_runs(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<GcRunEntry>>> {
    let _ = state.host.require_admin(&headers, "bank")?;
    Ok(Json(state.backend.list_gc_runs(25).await?))
}

async fn bank_gc_all(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.gc_all().await?))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachixPinRevision {
    #[serde(rename = "storePath")]
    pub store_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachixPin {
    pub name: String,
    #[serde(rename = "lastRevision")]
    pub last_revision: CachixPinRevision,
    pub caches: Vec<String>,
}

async fn bank_export_cachix_pins(State(state): State<Arc<BankRouteState>>) -> Response {
    match state.backend.export_cachix_pins().await {
        Ok(pins) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, "no-store")],
            Json(pins),
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}\n")).into_response(),
    }
}

async fn bank_put_cachix_pin(
    State(state): State<Arc<BankRouteState>>,
    AxumPath(name): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !validate_pin_name(&name) {
        return (StatusCode::NOT_FOUND, "not found\n").into_response();
    }
    let expected = state.backend.pin_token();
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    if expected.is_empty()
        || given.is_empty()
        || !constant_time_eq(given.as_bytes(), expected.as_bytes())
    {
        return (StatusCode::UNAUTHORIZED, "bad pin token\n").into_response();
    }
    if body.len() > 4096 {
        return (StatusCode::BAD_REQUEST, "body must be one store path\n").into_response();
    }
    let raw = String::from_utf8_lossy(&body);
    let trimmed = raw.trim();
    let store_path = if trimmed.starts_with('{') {
        serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|v| {
                v.get("storePath")
                    .or_else(|| v.get("store_path"))
                    .and_then(|s| s.as_str())
                    .map(str::trim)
                    .map(str::to_owned)
            })
            .unwrap_or_default()
    } else {
        trimmed.chars().take(512).collect()
    };
    if !validate_store_path(&store_path) {
        return (StatusCode::BAD_REQUEST, "body must be one store path\n").into_response();
    }
    match state.backend.find_cache_holding_path(&store_path).await {
        Ok(Some(cache)) => {
            if let Err(e) = state
                .backend
                .put_pin(
                    &PutPinReq {
                        cache,
                        name: name.clone(),
                        store_path: store_path.clone(),
                    },
                    "ci-token",
                )
                .await
            {
                return (
                    StatusCode::from_u16(e.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    format!("{}\n", e.0.message),
                )
                    .into_response();
            }
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                format!("{name} -> {store_path}\n"),
            )
                .into_response()
        }
        Ok(None) => (
            StatusCode::CONFLICT,
            "path is not in the cache; push it first\n",
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}\n", e.0.message),
        )
            .into_response(),
    }
}

struct GcRunningGuard<'a>(&'a AtomicBool);

impl Drop for GcRunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub struct BankBackend {
    http: reqwest::Client,
    base_url: String,
    host_header: Option<String>,
    token: TokenFileLoader,
    pins_db_path: Option<PathBuf>,
    legacy_pins_json: Option<PathBuf>,
    legacy_pins_migrated: AtomicBool,
    pin_token_env: Option<String>,
    pin_token_file: TokenFileLoader,
    gc_running: AtomicBool,
    gc_last: Mutex<String>,
    cache: BffCache,
}

impl BankBackend {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        http: reqwest::Client,
        base_url: String,
        host_header: Option<String>,
        token: TokenFileLoader,
        _server_db: Option<PathBuf>,
        _admin_bin: String,
        _server_config: Option<PathBuf>,
        pins_db_path: Option<PathBuf>,
        legacy_pins_json: Option<PathBuf>,
        pin_token_env: Option<String>,
        pin_token_file: TokenFileLoader,
        cache: BffCache,
    ) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            host_header,
            token,
            pins_db_path,
            legacy_pins_json,
            legacy_pins_migrated: AtomicBool::new(false),
            pin_token_env,
            pin_token_file,
            gc_running: AtomicBool::new(false),
            gc_last: Mutex::new("not run since startup".to_owned()),
            cache,
        }
    }

    pub fn with_ui_db(self, _ui_db: Option<PathBuf>) -> Self {
        self
    }

    pub fn with_gc_cmd(self, _gc_cmd: Option<String>) -> Self {
        self
    }

    pub fn pin_token(&self) -> String {
        if let Some(tok) = self.pin_token_file.get() {
            let trimmed = tok.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        self.pin_token_env
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_owned()
    }

    pub fn pin_token_status(&self, reveal: bool) -> PinTokenStatus {
        let secret = self.pin_token();
        if secret.is_empty() {
            return PinTokenStatus {
                configured: false,
                masked: String::new(),
                token: None,
            };
        }
        PinTokenStatus {
            configured: true,
            masked: mask_secret(&secret),
            token: if reveal { Some(secret) } else { None },
        }
    }

    fn extra_headers(&self) -> Vec<(&str, &str)> {
        match &self.host_header {
            Some(h) => vec![("host", h.as_str())],
            None => Vec::new(),
        }
    }

    pub async fn list_caches(&self, include_deleted: bool) -> BffResult<Vec<CacheSummary>> {
        let hdrs = self.extra_headers();
        let url = if include_deleted {
            format!("{}/api/v1/caches?include_deleted=true", self.base_url)
        } else {
            format!("{}/api/v1/caches", self.base_url)
        };
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        let arr = val
            .get("caches")
            .and_then(|v| v.as_array())
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(arr.iter().map(parse_cache_summary).collect())
    }

    pub async fn restore_cache(&self, cache: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/restore",
            self.base_url,
            encode_segment(cache)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("restored cache {cache}"),
            redirect: None,
        })
    }

    pub async fn get_cache_stats(&self, cache: &str) -> BffResult<serde_json::Value> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/stats",
            self.base_url,
            encode_segment(cache)
        );
        send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await
    }

    fn read_legacy_pins(&self) -> Vec<PinEntry> {
        let mut by_key: BTreeMap<(String, String), PinEntry> = BTreeMap::new();

        if let Some(json_path) = self.legacy_pins_json.as_deref()
            && json_path.is_file()
            && let Ok(text) = std::fs::read_to_string(json_path)
            && let Ok(map) = serde_json::from_str::<BTreeMap<String, serde_json::Value>>(&text)
        {
            for (name, rec) in map {
                let store_path = rec
                    .get("storePath")
                    .or_else(|| rec.get("store_path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                if store_path.is_empty() {
                    continue;
                }
                let cache = rec
                    .get("cache")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("packages")
                    .to_owned();
                let updated_at = rec
                    .get("updatedAt")
                    .or_else(|| rec.get("updated_at"))
                    .or_else(|| rec.get("updated"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                let updated_by = rec
                    .get("updatedBy")
                    .or_else(|| rec.get("updated_by"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                by_key.insert(
                    (cache.clone(), name.clone()),
                    PinEntry {
                        name,
                        store_path,
                        cache: cache.clone(),
                        caches: vec![cache],
                        source: rec
                            .get("source")
                            .and_then(|v| v.as_str())
                            .unwrap_or("legacy")
                            .to_owned(),
                        updated_at,
                        updated_by,
                        closure_count: 1,
                        broken: false,
                        nar_size: None,
                    },
                );
            }
        }

        if let Some(db_path) = self.pins_db_path.as_deref()
            && db_path.is_file()
            && let Ok(conn) = rusqlite::Connection::open_with_flags(
                db_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            && let Ok(mut stmt) = conn.prepare(
                "SELECT cache, name, store_path, source, updated_at, updated_by FROM pins ORDER BY name",
            )
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0).unwrap_or_default(),
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3).unwrap_or_else(|_| "legacy".to_owned()),
                    row.get::<_, String>(4).unwrap_or_default(),
                    row.get::<_, Option<String>>(5).ok().flatten(),
                ))
            })
        {
            for (raw_cache, name, store_path, source, updated_at, updated_by) in rows.flatten() {
                if store_path.trim().is_empty() {
                    continue;
                }
                let cache = if raw_cache.trim().is_empty() {
                    "packages".to_owned()
                } else {
                    raw_cache
                };
                by_key.insert(
                    (cache.clone(), name.clone()),
                    PinEntry {
                        name,
                        store_path,
                        cache: cache.clone(),
                        caches: vec![cache],
                        source,
                        updated_at,
                        updated_by: updated_by.filter(|s| !s.is_empty()),
                        closure_count: 1,
                        broken: false,
                        nar_size: None,
                    },
                );
            }
        }

        by_key.into_values().collect()
    }

    fn delete_legacy_pin_record(&self, cache: Option<&str>, name: &str) {
        if let Some(db_path) = self.pins_db_path.as_deref()
            && db_path.is_file()
            && let Ok(conn) = rusqlite::Connection::open(db_path)
        {
            if let Some(c) = cache {
                let _ = conn.execute(
                    "DELETE FROM pins WHERE cache = ?1 AND name = ?2",
                    rusqlite::params![c, name],
                );
            } else {
                let _ = conn.execute("DELETE FROM pins WHERE name = ?1", rusqlite::params![name]);
            }
        }
    }

    async fn migrate_legacy_pins_once(&self, caches: &[CacheSummary]) -> usize {
        if self.legacy_pins_migrated.load(Ordering::Acquire) {
            return 0;
        }
        let legacy = self.read_legacy_pins();
        if legacy.is_empty() {
            self.legacy_pins_migrated.store(true, Ordering::Release);
            return 0;
        }
        if caches.is_empty() {
            return 0;
        }

        let cache_names: HashSet<&str> = caches.iter().map(|c| c.name.as_str()).collect();
        let fallback_cache = if cache_names.contains("packages") {
            "packages".to_owned()
        } else {
            caches[0].name.clone()
        };

        let existing_batches: Vec<(String, Vec<PinEntry>)> =
            stream::iter(caches.iter().map(|c| c.name.clone()).collect::<Vec<_>>())
                .map(|cname| async move {
                    let pins = self.fetch_cache_pins(&cname).await;
                    (cname, pins)
                })
                .buffer_unordered(8)
                .collect()
                .await;
        let mut existing: HashSet<(String, String)> = HashSet::new();
        let mut valid_by_name: HashSet<String> = HashSet::new();
        for (cname, pins) in existing_batches {
            for p in pins {
                if !p.broken {
                    valid_by_name.insert(p.name.clone());
                }
                existing.insert((cname.clone(), p.name));
            }
        }

        let hdrs = self.extra_headers();
        let mut migrated = 0usize;
        let mut all_synced = true;
        for pin in legacy {
            if !validate_pin_name(&pin.name) || !validate_store_path(&pin.store_path) {
                continue;
            }
            if valid_by_name.contains(&pin.name) {
                continue;
            }
            let target_cache =
                if let Ok(Some(found)) = self.find_cache_holding_path(&pin.store_path).await {
                    found
                } else if cache_names.contains(pin.cache.as_str()) {
                    pin.cache.clone()
                } else {
                    fallback_cache.clone()
                };
            if existing.contains(&(target_cache.clone(), pin.name.clone())) {
                continue;
            }
            let url = format!(
                "{}/{}/-/pins/{}?allow_missing=true",
                self.base_url,
                encode_segment(&target_cache),
                encode_segment(&pin.name)
            );
            let body = serde_json::json!({ "storePath": pin.store_path });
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
                Ok(_) => {
                    migrated += 1;
                    existing.insert((target_cache, pin.name));
                }
                Err(_) => {
                    all_synced = false;
                }
            }
        }

        if all_synced {
            self.legacy_pins_migrated.store(true, Ordering::Release);
        }
        migrated
    }

    async fn fetch_cache_pins(&self, cache: &str) -> Vec<PinEntry> {
        let hdrs = self.extra_headers();
        let v1_url = format!(
            "{}/api/v1/caches/{}/pins",
            self.base_url,
            encode_segment(cache)
        );
        if let Ok(val) = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &v1_url,
            None,
            &hdrs,
        )
        .await
            && let Some(arr) = val.get("items").and_then(|v| v.as_array())
        {
            return arr
                .iter()
                .filter_map(|p| {
                    let name = p.get("name").and_then(|v| v.as_str())?.to_owned();
                    let store_path = p.get("store_path").and_then(|v| v.as_str())?.to_owned();
                    if store_path.is_empty() {
                        return None;
                    }
                    Some(PinEntry {
                        name,
                        store_path,
                        cache: cache.to_owned(),
                        caches: vec![cache.to_owned()],
                        source: "api".to_owned(),
                        updated_at: p
                            .get("updated_at")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        updated_by: p
                            .get("updated_by")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                        closure_count: 1,
                        broken: p.get("broken").and_then(|v| v.as_bool()).unwrap_or(false),
                        nar_size: p.get("nar_size").and_then(|v| v.as_u64()),
                    })
                })
                .collect();
        }

        let legacy_url = format!("{}/{}/-/pins", self.base_url, encode_segment(cache));
        let Ok(map) = send_json_with_token::<BTreeMap<String, serde_json::Value>>(
            &self.http,
            &self.token,
            Method::GET,
            &legacy_url,
            None,
            &hdrs,
        )
        .await
        else {
            return Vec::new();
        };
        map.into_iter()
            .filter_map(|(name, rec)| {
                let store_path = rec
                    .get("storePath")
                    .or_else(|| rec.get("store_path"))
                    .and_then(|v| v.as_str())?
                    .to_owned();
                if store_path.is_empty() {
                    return None;
                }
                Some(PinEntry {
                    name,
                    store_path,
                    cache: cache.to_owned(),
                    caches: vec![cache.to_owned()],
                    source: "api".to_owned(),
                    updated_at: rec
                        .get("updatedAt")
                        .or_else(|| rec.get("updated_at"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    updated_by: rec
                        .get("updatedBy")
                        .or_else(|| rec.get("updated_by"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    closure_count: 1,
                    broken: false,
                    nar_size: None,
                })
            })
            .collect()
    }

    async fn find_cache_holding_path(&self, store_path: &str) -> BffResult<Option<String>> {
        let Some(hash) = extract_nix_hash(store_path) else {
            return Ok(None);
        };
        let caches = self.list_caches(false).await?;
        let hdrs = self.extra_headers();
        for c in caches {
            let url = format!(
                "{}/api/v1/caches/{}/objects/{}",
                self.base_url,
                encode_segment(&c.name),
                hash
            );
            if send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &url,
                None,
                &hdrs,
            )
            .await
            .is_ok()
            {
                return Ok(Some(c.name));
            }
        }
        Ok(None)
    }

    pub async fn export_cachix_pins(&self) -> anyhow::Result<Vec<CachixPin>> {
        let caches = self
            .list_caches(false)
            .await
            .map_err(|e| anyhow::anyhow!("{}", e.0.message))?;
        let _ = self.migrate_legacy_pins_once(&caches).await;
        let public_caches: Vec<String> = caches
            .iter()
            .filter(|c| c.is_public)
            .map(|c| c.name.clone())
            .collect();
        let public_set: HashSet<String> = public_caches.iter().cloned().collect();
        let batches: Vec<Vec<PinEntry>> = stream::iter(public_caches)
            .map(|cname| async move { self.fetch_cache_pins(&cname).await })
            .buffer_unordered(8)
            .collect()
            .await;

        let mut merged: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
        for pin in batches.into_iter().flatten() {
            if !pin.broken && !pin.store_path.is_empty() {
                merged
                    .entry((pin.name, pin.store_path))
                    .or_default()
                    .insert(pin.cache);
            }
        }
        if !self.legacy_pins_migrated.load(Ordering::Acquire) {
            for pin in self.read_legacy_pins() {
                if !pin.store_path.is_empty() && public_set.contains(&pin.cache) {
                    merged
                        .entry((pin.name, pin.store_path))
                        .or_default()
                        .insert(pin.cache);
                }
            }
        }
        Ok(merged
            .into_iter()
            .map(|((name, store_path), caches)| CachixPin {
                name,
                last_revision: CachixPinRevision { store_path },
                caches: caches.into_iter().collect(),
            })
            .collect())
    }

    pub async fn overview(&self) -> BffResult<BankOverview> {
        const KEY: &str = "bank:overview";
        if let Some(ov) = self.cache.get_json::<BankOverview>(KEY).await {
            return Ok(ov);
        }
        let hdrs = self.extra_headers();
        let readyz = fetch_readyz(&self.http, &self.base_url, "bank").await;
        let mut caches = self.list_caches(false).await.unwrap_or_default();

        let stats_url = format!("{}/api/v1/stats", self.base_url);
        let global_stats = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &stats_url,
            None,
            &hdrs,
        )
        .await
        .ok();

        let mut storage = CacheStorageOverview {
            gc_running: self.gc_running.load(Ordering::Relaxed),
            gc_last: self
                .gc_last
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            pin_token_set: !self.pin_token().is_empty(),
            ..CacheStorageOverview::default()
        };
        let mut analytics = StorageAnalytics::default();
        let mut lfs = LfsOverview {
            enabled: true,
            object_count: 0,
            total_bytes: 0,
        };

        if let Some(st) = &global_stats {
            storage.stored_bytes = st
                .get("unique_chunk_bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            storage.valid_chunks = st.get("valid_chunks").and_then(|v| v.as_u64()).unwrap_or(0);
            storage.deleted_chunks = st
                .get("deleted_chunks")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            analytics.uncompressed_nar_bytes = st
                .get("nar_logical_bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            analytics.compressed_chunk_bytes = storage.stored_bytes;
            analytics.blob_bytes = st
                .get("blob_logical_bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            lfs.object_count = st
                .get("counts")
                .and_then(|c| c.get("lfs_objects"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if let Some(arr) = st.get("top_objects").and_then(|v| v.as_array()) {
                analytics.top_paths = arr
                    .iter()
                    .filter_map(|item| {
                        let store_path = item.get("store_path")?.as_str()?.to_owned();
                        let (split_hash, name) = split_store_path(&store_path);
                        let hash = item
                            .get("store_path_hash")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .unwrap_or(split_hash);
                        Some(TopPathEntry {
                            cache: item
                                .get("cache")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned(),
                            store_path,
                            name,
                            hash,
                            nar_size_bytes: item
                                .get("nar_size")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0),
                            system: item
                                .get("system")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned(),
                            created_at: item
                                .get("created_at")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned(),
                        })
                    })
                    .collect();
            }
        }

        if let Ok(runs) = self.list_gc_runs(1).await
            && let Some(last) = runs.first()
        {
            let when = last
                .finished_at
                .as_deref()
                .unwrap_or(last.started_at.as_str());
            let short_when = if when.len() >= 16 {
                when[..16].replace('T', " ")
            } else {
                when.to_owned()
            };
            storage.gc_last = format!(
                "{} at {short_when} ({} chunks, {} objects)",
                last.status, last.chunks_deleted, last.objects_deleted
            );
        }

        let migrated_pins = self.migrate_legacy_pins_once(&caches).await;
        let pin_targets: Vec<String> =
            if migrated_pins > 0 || caches.iter().all(|c| c.pin_count == 0) {
                caches.iter().map(|c| c.name.clone()).collect()
            } else {
                caches
                    .iter()
                    .filter(|c| c.pin_count > 0)
                    .map(|c| c.name.clone())
                    .collect()
            };
        let pin_batches: Vec<Vec<PinEntry>> = stream::iter(pin_targets)
            .map(|cname| async move { self.fetch_cache_pins(&cname).await })
            .buffer_unordered(8)
            .collect()
            .await;

        let mut merged_pins: BTreeMap<(String, String), PinEntry> = BTreeMap::new();
        let mut cache_pin_counts: HashMap<String, u64> = HashMap::new();
        for p in pin_batches.into_iter().flatten() {
            *cache_pin_counts.entry(p.cache.clone()).or_insert(0) += 1;
            let key = (p.name.clone(), p.store_path.clone());
            merged_pins
                .entry(key)
                .and_modify(|existing| {
                    if !existing.caches.contains(&p.cache) {
                        existing.caches.push(p.cache.clone());
                    }
                    existing.broken &= p.broken;
                })
                .or_insert(p);
        }
        if !self.legacy_pins_migrated.load(Ordering::Acquire) {
            let valid_caches: HashSet<String> = caches.iter().map(|c| c.name.clone()).collect();
            let default_cache = if valid_caches.contains("packages") {
                Some("packages".to_owned())
            } else {
                caches.first().map(|c| c.name.clone())
            };
            for mut p in self.read_legacy_pins() {
                if !valid_caches.contains(&p.cache)
                    && let Some(ref fb) = default_cache
                {
                    p.cache = fb.clone();
                    p.caches = vec![fb.clone()];
                }
                let key = (p.name.clone(), p.store_path.clone());
                if let std::collections::btree_map::Entry::Vacant(e) = merged_pins.entry(key) {
                    *cache_pin_counts.entry(p.cache.clone()).or_insert(0) += 1;
                    e.insert(p);
                }
            }
        }
        for c in &mut caches {
            if let Some(&cnt) = cache_pin_counts.get(&c.name)
                && cnt > c.pin_count
            {
                c.pin_count = cnt;
            }
        }
        let pins: Vec<PinEntry> = merged_pins.into_values().collect();

        let art_targets: Vec<String> = caches
            .iter()
            .filter(|c| c.artifact_count > 0)
            .take(8)
            .map(|c| c.name.clone())
            .collect();
        let art_batches: Vec<(String, Vec<ArtifactEntry>, u64)> = stream::iter(art_targets)
            .map(|cname| {
                let hdrs = hdrs.clone();
                async move {
                    let url = format!(
                        "{}/{}/artifacts?limit=100",
                        self.base_url,
                        encode_segment(&cname)
                    );
                    let arts = match send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &url,
                        None,
                        &hdrs,
                    )
                    .await
                    {
                        Ok(val) => val
                            .get("artifacts")
                            .and_then(|v| v.as_array())
                            .or_else(|| val.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .map(|a| parse_artifact_value(&cname, a))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        Err(_) => Vec::new(),
                    };
                    let rel_url = format!(
                        "{}/api/v1/caches/{}/releases?limit=1",
                        self.base_url,
                        encode_segment(&cname)
                    );
                    let rel_total = send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &rel_url,
                        None,
                        &hdrs,
                    )
                    .await
                    .ok()
                    .and_then(|v| v.get("total").and_then(|t| t.as_u64()))
                    .unwrap_or(0);
                    (cname, arts, rel_total)
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;

        let mut release_counts: HashMap<String, u64> = HashMap::new();
        let mut artifacts = Vec::new();
        for (cname, list, rel_total) in art_batches {
            release_counts.insert(cname, rel_total);
            for a in list {
                analytics.artifact_bytes = analytics.artifact_bytes.saturating_add(a.size_bytes);
                artifacts.push(a);
            }
        }
        for c in &mut caches {
            if let Some(&rc) = release_counts.get(&c.name) {
                c.release_count = rc;
            }
        }

        let oci_targets: Vec<String> = caches
            .iter()
            .filter(|c| c.oci_count > 0)
            .map(|c| c.name.clone())
            .collect();
        let oci_batches: Vec<Vec<OciRepoSummary>> = stream::iter(oci_targets)
            .map(|cname| {
                let hdrs = hdrs.clone();
                async move {
                    let url = format!(
                        "{}/api/v1/caches/{}/oci/repos?limit=100",
                        self.base_url,
                        encode_segment(&cname)
                    );
                    let Ok(val) = send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &url,
                        None,
                        &hdrs,
                    )
                    .await
                    else {
                        return Vec::new();
                    };
                    val.get("items")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|item| OciRepoSummary {
                                    cache: cname.clone(),
                                    name: item
                                        .get("repository")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                    tags: Vec::new(),
                                    manifest_count: item
                                        .get("manifest_count")
                                        .and_then(|v| v.as_u64())
                                        .unwrap_or(0),
                                    total_bytes: item
                                        .get("total_size_bytes")
                                        .and_then(|v| v.as_u64())
                                        .unwrap_or(0),
                                    latest_created_at: item
                                        .get("last_pushed_at")
                                        .and_then(|v| v.as_str())
                                        .map(str::to_owned),
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;
        let oci_repos: Vec<OciRepoSummary> = oci_batches.into_iter().flatten().collect();
        analytics.oci_bytes = oci_repos.iter().map(|r| r.total_bytes).sum();

        let lfs_targets: Vec<String> = caches
            .iter()
            .filter(|c| c.lfs_count > 0)
            .map(|c| c.name.clone())
            .collect();
        let lfs_bytes_batches: Vec<u64> = stream::iter(lfs_targets)
            .map(|cname| {
                let hdrs = hdrs.clone();
                async move {
                    let url = format!(
                        "{}/api/v1/caches/{}/lfs/repos?limit=100",
                        self.base_url,
                        encode_segment(&cname)
                    );
                    send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &url,
                        None,
                        &hdrs,
                    )
                    .await
                    .ok()
                    .and_then(|v| v.get("items").and_then(|a| a.as_array()).cloned())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                item.get("total_size_bytes").and_then(|s| s.as_u64())
                            })
                            .sum::<u64>()
                    })
                    .unwrap_or(0)
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;
        lfs.total_bytes = lfs_bytes_batches.into_iter().sum();
        analytics.lfs_bytes = lfs.total_bytes;

        let metrics = self.fetch_metrics().await;

        let ov = BankOverview {
            caches,
            pins,
            storage,
            artifacts,
            oci_repos,
            lfs,
            readyz,
            analytics,
            metrics,
        };
        self.cache.put_json(KEY, &ov).await;
        Ok(ov)
    }

    pub async fn fetch_metrics(&self) -> Option<BankMetricsSnapshot> {
        let url = format!("{}/metrics", self.base_url);
        let mut req = self.http.get(&url).timeout(Duration::from_secs(2));
        if let Some(tok) = self.token.get() {
            req = req.bearer_auth(tok);
        }
        if let Some(ref h) = self.host_header {
            req = req.header("host", h.as_str());
        }
        let resp = req.send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let text = resp.text().await.ok()?;
        Some(parse_prometheus_metrics(&text))
    }

    pub async fn search_paths(&self, query: &str, include_private: bool) -> Vec<GlobalPathHit> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let caches = self.list_caches(false).await.unwrap_or_default();
        let targets: Vec<(String, bool)> = caches
            .into_iter()
            .filter(|c| include_private || c.is_public)
            .map(|c| (c.name, c.is_public))
            .collect();
        let hdrs = self.extra_headers();
        let batches: Vec<Vec<GlobalPathHit>> = stream::iter(targets)
            .map(|(cname, is_public)| {
                let hdrs = hdrs.clone();
                async move {
                    let url = format!(
                        "{}/api/v1/caches/{}/objects?q={}&limit=25",
                        self.base_url,
                        encode_segment(&cname),
                        encode_segment(q)
                    );
                    let Ok(val) = send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &url,
                        None,
                        &hdrs,
                    )
                    .await
                    else {
                        return Vec::new();
                    };
                    val.get("items")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|item| {
                                    let parsed = parse_object_item(&cname, item);
                                    GlobalPathHit {
                                        cache: cname.clone(),
                                        store_path: parsed.store_path,
                                        hash: parsed.hash,
                                        name: parsed.name,
                                        nar_size_bytes: parsed.nar_size_bytes,
                                        system: parsed.system,
                                        created_at: parsed.created_at,
                                        is_public,
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;

        let mut hits: Vec<GlobalPathHit> = batches.into_iter().flatten().collect();
        hits.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        hits.truncate(50);
        hits
    }

    pub async fn get_path_detail(
        &self,
        cache: &str,
        store_path: &str,
        is_public: bool,
    ) -> BffResult<StorePathDetail> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let Some(hash) = extract_nix_hash(store_path) else {
            return Err(BffError::bad_request("invalid store path or hash"));
        };
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/objects/{}",
            self.base_url,
            encode_segment(cache),
            hash
        );
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        let mut detail = parse_object_detail(cache, is_public, &val);
        if is_valid_nix_hash(&detail.hash) {
            let narinfo_url = format!(
                "{}/{}/{}.narinfo",
                self.base_url,
                encode_segment(cache),
                detail.hash
            );
            if let Ok(raw) = send_text_with_token(
                &self.http,
                &self.token,
                Method::GET,
                &narinfo_url,
                None,
                &hdrs,
            )
            .await
            {
                detail.raw_narinfo = Some(raw);
            }
        }
        Ok(detail)
    }

    pub async fn get_nar_ls(&self, cache: &str, hash: &str) -> BffResult<serde_json::Value> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let clean = hash.strip_suffix(".ls").unwrap_or(hash);
        if !is_valid_nix_hash(clean) {
            return Err(BffError::bad_request("invalid store path hash"));
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/{}/{clean}.ls", self.base_url, encode_segment(cache));
        send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await
    }

    pub async fn bulk_delete_paths(
        &self,
        cache: &str,
        paths: &[String],
    ) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        if paths.is_empty() {
            return Err(BffError::bad_request("no paths selected"));
        }
        let hashes: Vec<String> = paths.iter().filter_map(|p| extract_nix_hash(p)).collect();
        if hashes.is_empty() {
            return Err(BffError::bad_request("no valid store paths selected"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/objects/delete-batch",
            self.base_url,
            encode_segment(cache)
        );
        let body = serde_json::json!({
            "store_path_hashes": hashes,
            "force": false,
        });
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        let deleted = val
            .get("deleted_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let skipped = val
            .get("skipped_pinned")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        if deleted > 0 {
            self.cache.invalidate("bank:overview").await;
        }
        let msg = if skipped > 0 {
            format!("deleted {deleted} path(s); skipped {skipped} pinned/needed")
        } else {
            format!("deleted {deleted} path(s)")
        };
        Ok(ActionResult {
            ok: true,
            message: msg,
            redirect: None,
        })
    }

    pub async fn bulk_delete_pins(&self, names: &[String]) -> BffResult<ActionResult> {
        if names.is_empty() {
            return Err(BffError::bad_request("no pins selected"));
        }
        let mut removed = 0usize;
        for name in names {
            if validate_pin_name(name) && self.delete_pin(None, name).await.is_ok() {
                removed += 1;
            }
        }
        Ok(ActionResult {
            ok: true,
            message: format!("unpinned {removed} pin(s)"),
            redirect: None,
        })
    }

    pub async fn proxy_stream_get(
        &self,
        url: &str,
        is_public: bool,
        filename: Option<&str>,
    ) -> BffResult<Response> {
        let mut resp_opt = None;
        for attempt in 0..2 {
            let mut req = self.http.get(url);
            if let Some(tok) = self.token.get() {
                req = req.bearer_auth(tok);
            }
            if let Some(ref h) = self.host_header {
                req = req.header("host", h.as_str());
            }
            let resp = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("upstream download failed: {e}")))?;
            if resp.status() == StatusCode::UNAUTHORIZED
                && attempt == 0
                && self.token.path().is_some()
            {
                self.token.reload();
                continue;
            }
            resp_opt = Some(resp);
            break;
        }
        let resp =
            resp_opt.ok_or_else(|| BffError::unauthorized("upstream rejected credentials"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(status, &text));
        }
        let content_type = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let content_len = resp
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = Body::from_stream(resp.bytes_stream());
        let mut out = Response::new(body);
        *out.status_mut() = StatusCode::OK;
        let hdrs = out.headers_mut();
        if let Ok(hv) = HeaderValue::from_str(&content_type) {
            hdrs.insert(header::CONTENT_TYPE, hv);
        }
        if let Some(cl) = content_len
            && let Ok(hv) = HeaderValue::from_str(&cl)
        {
            hdrs.insert(header::CONTENT_LENGTH, hv);
        }
        if let Some(fname) = filename {
            let safe: String = fname
                .chars()
                .filter(|c| !matches!(c, '"' | '\\' | '\r' | '\n'))
                .collect();
            if !safe.is_empty()
                && let Ok(hv) = HeaderValue::from_str(&format!("attachment; filename=\"{safe}\""))
            {
                hdrs.insert(header::CONTENT_DISPOSITION, hv);
            }
        }
        hdrs.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(if is_public {
                "public, max-age=60"
            } else {
                "no-store"
            }),
        );
        Ok(out)
    }

    pub async fn list_paths(
        &self,
        cache: &str,
        state_filter: Option<&str>,
        system_filter: Option<&str>,
        query: Option<&str>,
        page: usize,
    ) -> BffResult<PathListResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let per_page = 100usize;
        let page = page.max(1);
        let sf = state_filter
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
        let q_trim = query.map(str::trim).filter(|s| !s.is_empty());
        let sys_trim = system_filter.map(str::trim).filter(|s| !s.is_empty());

        let needs_age_filter = sf.is_some_and(|s| {
            s.eq_ignore_ascii_case("unpinned")
                || s.eq_ignore_ascii_case("new")
                || s.eq_ignore_ascii_case("kept")
        });

        let mut params = Vec::new();
        if let Some(q) = q_trim {
            params.push(format!("q={}", encode_segment(q)));
        }
        if let Some(sys) = sys_trim {
            params.push(format!("system={}", encode_segment(sys)));
        }
        if sf.is_some_and(|s| s.eq_ignore_ascii_case("pinned")) {
            params.push("pinned=true".to_owned());
        } else if needs_age_filter {
            params.push("pinned=false".to_owned());
        }
        if needs_age_filter {
            params.push("limit=1000".to_owned());
            params.push("offset=0".to_owned());
        } else {
            params.push(format!("limit={per_page}"));
            params.push(format!("offset={}", (page - 1) * per_page));
        }

        let url = format!(
            "{}/api/v1/caches/{}/objects?{}",
            self.base_url,
            encode_segment(cache),
            params.join("&")
        );
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        let raw_total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let parsed_items: Vec<StorePathItem> = val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(|it| parse_object_item(cache, it)).collect())
            .unwrap_or_default();

        let (all_total_url, pinned_total_url) = (
            format!(
                "{}/api/v1/caches/{}/objects?limit=1",
                self.base_url,
                encode_segment(cache)
            ),
            format!(
                "{}/api/v1/caches/{}/objects?limit=1&pinned=true",
                self.base_url,
                encode_segment(cache)
            ),
        );
        let (all_total, pinned_total) = tokio::join!(
            async {
                send_json_with_token::<serde_json::Value>(
                    &self.http,
                    &self.token,
                    Method::GET,
                    &all_total_url,
                    None,
                    &hdrs,
                )
                .await
                .ok()
                .and_then(|v| v.get("total").and_then(|t| t.as_u64()))
                .unwrap_or(raw_total as u64) as usize
            },
            async {
                send_json_with_token::<serde_json::Value>(
                    &self.http,
                    &self.token,
                    Method::GET,
                    &pinned_total_url,
                    None,
                    &hdrs,
                )
                .await
                .ok()
                .and_then(|v| v.get("total").and_then(|t| t.as_u64()))
                .unwrap_or(0) as usize
            }
        );

        let mut systems_set: BTreeSet<String> = SYSTEMS.iter().map(|s| (*s).to_owned()).collect();
        for item in &parsed_items {
            if !item.system.is_empty() {
                systems_set.insert(item.system.clone());
            }
        }

        let mut counts = BTreeMap::from([
            ("all".to_owned(), all_total),
            ("pinned".to_owned(), pinned_total),
            ("needed".to_owned(), 0usize),
            ("kept".to_owned(), 0usize),
            ("unpinned".to_owned(), 0usize),
            ("new".to_owned(), 0usize),
        ]);
        let non_pinned = all_total.saturating_sub(pinned_total);
        if is_pruned_cache(cache) {
            let new_cnt = parsed_items
                .iter()
                .filter(|i| i.state == Some(PathRetentionState::New))
                .count();
            counts.insert("new".to_owned(), new_cnt);
            counts.insert("unpinned".to_owned(), non_pinned.saturating_sub(new_cnt));
        } else {
            counts.insert("kept".to_owned(), non_pinned);
        }

        let (page_items, total, total_pages, page) = if needs_age_filter {
            let mut filtered: Vec<StorePathItem> = parsed_items
                .into_iter()
                .filter(|item| {
                    sf.is_none_or(|f| {
                        item.state
                            .map(retention_state_key)
                            .unwrap_or("kept")
                            .eq_ignore_ascii_case(f)
                    })
                })
                .collect();
            let total = filtered.len();
            let total_pages = total.div_ceil(per_page).max(1);
            let page = page.clamp(1, total_pages);
            let start = (page - 1) * per_page;
            let slice = if start < filtered.len() {
                filtered
                    .drain(start..(start + per_page).min(filtered.len()))
                    .collect()
            } else {
                Vec::new()
            };
            (slice, total, total_pages, page)
        } else {
            let total_pages = raw_total.div_ceil(per_page).max(1);
            let page = page.clamp(1, total_pages);
            (parsed_items, raw_total, total_pages, page)
        };

        Ok(PathListResult {
            items: page_items,
            total,
            page,
            total_pages,
            counts,
            systems: systems_set.into_iter().collect(),
        })
    }

    pub async fn delete_path(&self, cache: &str, store_path: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let Some(hash) = extract_nix_hash(store_path) else {
            return Err(BffError::bad_request("not a valid store path"));
        };
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/objects/{}",
            self.base_url,
            encode_segment(cache),
            hash
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: "deleted store path".to_owned(),
            redirect: None,
        })
    }

    pub async fn create_cache(&self, req: &CreateCacheReq) -> BffResult<ActionResult> {
        if !validate_cache_name(&req.name) {
            return Err(BffError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/_api/v1/cache-config/{}",
            self.base_url,
            encode_segment(&req.name)
        );
        let mut body = serde_json::json!({
            "keypair": "Generate",
            "is_public": req.is_public,
            "store_dir": "/nix/store",
            "priority": 41,
            "upstream_cache_key_names": ["cache.nixos.org-1"],
        });
        if let Some(quota) = req.quota_bytes {
            body["quota_bytes"] = serde_json::json!(quota);
        }
        if let Some(ref ret) = req.retention_period {
            body["retention_period"] = match ret {
                CacheRetentionConfig::Global => serde_json::json!("Global"),
                CacheRetentionConfig::Period(secs) => serde_json::json!({ "Period": secs }),
            };
        }
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("created {}", req.name),
            redirect: None,
        })
    }

    pub async fn get_cache_config(&self, cache: &str) -> BffResult<CacheConfigInfo> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/_api/v1/cache-config/{}",
            self.base_url,
            encode_segment(cache)
        );
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        let retention_period = val.get("retention_period").and_then(|v| {
            if v.as_str() == Some("Global") {
                Some(CacheRetentionConfig::Global)
            } else {
                v.get("Period")
                    .and_then(|p| p.as_u64())
                    .map(|secs| CacheRetentionConfig::Period(secs.min(u32::MAX as u64) as u32))
            }
        });
        Ok(CacheConfigInfo {
            substituter_endpoint: val
                .get("substituter_endpoint")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            api_endpoint: val
                .get("api_endpoint")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            public_key: val
                .get("public_key")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            is_public: val
                .get("is_public")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            store_dir: val
                .get("store_dir")
                .and_then(|v| v.as_str())
                .unwrap_or("/nix/store")
                .to_owned(),
            priority: val.get("priority").and_then(|v| v.as_i64()).unwrap_or(41) as i32,
            upstream_cache_key_names: val
                .get("upstream_cache_key_names")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            retention_period,
            quota_bytes: val.get("quota_bytes").and_then(|v| v.as_u64()),
        })
    }

    pub async fn update_cache(&self, cache: &str, is_public: bool) -> BffResult<ActionResult> {
        self.configure_cache(
            cache,
            &UpdateCacheReq {
                is_public: Some(is_public),
                ..UpdateCacheReq::default()
            },
        )
        .await
    }

    pub async fn configure_cache(
        &self,
        cache: &str,
        req: &UpdateCacheReq,
    ) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        let mut payload = serde_json::Map::new();
        if let Some(is_public) = req.is_public {
            payload.insert("is_public".to_owned(), serde_json::json!(is_public));
        }
        if let Some(priority) = req.priority {
            payload.insert("priority".to_owned(), serde_json::json!(priority));
        }
        if let Some(ref store_dir) = req.store_dir {
            let trimmed = store_dir.trim();
            if trimmed.is_empty() || !trimmed.starts_with('/') {
                return Err(BffError::bad_request("store_dir must be an absolute path"));
            }
            payload.insert("store_dir".to_owned(), serde_json::json!(trimmed));
        }
        if let Some(ref keys) = req.upstream_cache_key_names {
            let cleaned: Vec<String> = keys
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
            payload.insert(
                "upstream_cache_key_names".to_owned(),
                serde_json::json!(cleaned),
            );
        }
        if let Some(ref ret) = req.retention_period {
            let val = match ret {
                CacheRetentionConfig::Global => serde_json::json!("Global"),
                CacheRetentionConfig::Period(secs) => serde_json::json!({ "Period": secs }),
            };
            payload.insert("retention_period".to_owned(), val);
        }
        if let Some(quota_opt) = req.quota_bytes {
            payload.insert("quota_bytes".to_owned(), serde_json::json!(quota_opt));
        }
        if req.rotate_keypair {
            payload.insert("keypair".to_owned(), serde_json::json!("Generate"));
        }
        if payload.is_empty() {
            return Err(BffError::bad_request("no configuration changes specified"));
        }

        let hdrs = self.extra_headers();
        let url = format!(
            "{}/_api/v1/cache-config/{}",
            self.base_url,
            encode_segment(cache)
        );
        let body = serde_json::Value::Object(payload);
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("bank:overview").await;
        let msg = if req.rotate_keypair {
            "signing keypair rotated".to_owned()
        } else if req.is_public.is_some()
            && req.priority.is_none()
            && req.store_dir.is_none()
            && req.upstream_cache_key_names.is_none()
            && req.retention_period.is_none()
            && req.quota_bytes.is_none()
        {
            "visibility updated".to_owned()
        } else {
            "cache configuration updated".to_owned()
        };
        Ok(ActionResult {
            ok: true,
            message: msg,
            redirect: None,
        })
    }

    pub async fn list_oci(&self, cache: &str) -> BffResult<OciCacheListing> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let repos_url = format!(
            "{}/api/v1/caches/{}/oci/repos?limit=100",
            self.base_url,
            encode_segment(cache)
        );
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::GET,
            &repos_url,
            None,
            &hdrs,
        )
        .await?;
        let repo_items = val
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let details: Vec<OciRepoDetail> = stream::iter(repo_items)
            .map(|item| {
                let hdrs = hdrs.clone();
                async move {
                    let repo_name = item
                        .get("repository")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned();
                    let total_bytes = item
                        .get("total_size_bytes")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let m_url = format!(
                        "{}/api/v1/caches/{}/oci/repos/{}/manifests?limit=100",
                        self.base_url,
                        encode_segment(cache),
                        encode_path_segments(&repo_name)
                    );
                    let m_val = send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &m_url,
                        None,
                        &hdrs,
                    )
                    .await
                    .ok();
                    let mut all_tags = BTreeSet::new();
                    let manifests: Vec<OciManifestEntry> = m_val
                        .as_ref()
                        .and_then(|v| v.get("items"))
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|m| {
                                    let tags: Vec<String> = m
                                        .get("tags")
                                        .and_then(|v| v.as_array())
                                        .map(|ta| {
                                            ta.iter()
                                                .filter_map(|t| t.as_str().map(str::to_owned))
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    for t in &tags {
                                        all_tags.insert(t.clone());
                                    }
                                    OciManifestEntry {
                                        digest: m
                                            .get("digest")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        media_type: m
                                            .get("media_type")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        size_bytes: m
                                            .get("size")
                                            .and_then(|v| v.as_u64())
                                            .unwrap_or(0),
                                        layer_count: m
                                            .get("layer_count")
                                            .and_then(|v| v.as_u64())
                                            .unwrap_or(0),
                                        tags,
                                        subject_digest: m
                                            .get("subject_digest")
                                            .and_then(|v| v.as_str())
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_owned),
                                        created_by: m
                                            .get("created_by")
                                            .and_then(|v| v.as_str())
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_owned),
                                        created_at: m
                                            .get("created_at")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        download_count: m
                                            .get("download_count")
                                            .and_then(|v| v.as_u64())
                                            .unwrap_or(0),
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    OciRepoDetail {
                        name: repo_name,
                        tags: all_tags.into_iter().collect(),
                        manifests,
                        total_bytes,
                    }
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;

        Ok(OciCacheListing { repos: details })
    }

    pub async fn inspect_oci_manifest(
        &self,
        cache: &str,
        repo: &str,
        reference: &str,
    ) -> BffResult<OciManifestInspect> {
        if !validate_cache_name(cache)
            || !validate_oci_repo_slug(repo)
            || !validate_oci_ref(reference)
        {
            return Err(BffError::bad_request(
                "invalid OCI cache, repo, or reference",
            ));
        }
        let hdrs = self.extra_headers();
        let v1_url = format!(
            "{}/api/v1/caches/{}/oci/repos/{}/manifests/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(repo),
            encode_segment(reference)
        );
        let v1_val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &v1_url, None, &hdrs)
                .await?;

        let digest = v1_val
            .get("digest")
            .and_then(|v| v.as_str())
            .unwrap_or(reference)
            .to_owned();
        let media_type = v1_val
            .get("media_type")
            .and_then(|v| v.as_str())
            .unwrap_or("application/vnd.oci.image.manifest.v1+json")
            .to_owned();
        let download_count = v1_val
            .get("download_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        let referrers: Vec<OciReferrerItem> = v1_val
            .get("referrers")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|item| {
                        let annotations = item
                            .get("annotations")
                            .and_then(|v| v.as_object())
                            .map(|obj| {
                                obj.iter()
                                    .filter_map(|(k, v)| {
                                        v.as_str().map(|s| (k.clone(), s.to_owned()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        OciReferrerItem {
                            digest: item
                                .get("digest")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned(),
                            media_type: item
                                .get("media_type")
                                .or_else(|| item.get("mediaType"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned(),
                            artifact_type: item
                                .get("artifact_type")
                                .or_else(|| item.get("artifactType"))
                                .and_then(|v| v.as_str())
                                .map(str::to_owned),
                            size_bytes: item.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                            annotations,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let attestations = if digest.starts_with("sha256:") {
            let att_url = format!(
                "{}/api/v1/caches/{}/oci/repos/{}/attestations/{}",
                self.base_url,
                encode_segment(cache),
                encode_path_segments(repo),
                encode_segment(&digest)
            );
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &att_url,
                None,
                &hdrs,
            )
            .await
            .ok()
            .map(|v| parse_oci_attestations(&v))
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        let raw_url = format!(
            "{}/v2/{}/{}/manifests/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(repo),
            encode_segment(reference)
        );
        let manifest_json = send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &raw_url,
            None,
            &hdrs,
        )
        .await
        .unwrap_or(v1_val);

        Ok(OciManifestInspect {
            repo: repo.to_owned(),
            reference: reference.to_owned(),
            digest,
            media_type,
            manifest_json,
            referrers,
            download_count,
            attestations,
        })
    }

    pub async fn delete_oci_manifest(
        &self,
        cache: &str,
        repo: &str,
        reference: &str,
    ) -> BffResult<ActionResult> {
        if !validate_cache_name(cache)
            || !validate_oci_repo_slug(repo)
            || !validate_oci_ref(reference)
        {
            return Err(BffError::bad_request(
                "invalid OCI cache, repo, or reference",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/v2/{}/{}/manifests/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(repo),
            encode_segment(reference)
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted OCI {repo}:{reference}"),
            redirect: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_cache_artifacts(
        &self,
        cache: &str,
        prefix: Option<&str>,
        kind: Option<&str>,
        repo: Option<&str>,
        platform: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> BffResult<Vec<ArtifactEntry>> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let mut params = vec![format!("limit={limit}"), format!("offset={offset}")];
        if let Some(p) = prefix.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(format!("prefix={}", encode_segment(p)));
        }
        if let Some(k) = kind.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(format!("kind={}", encode_segment(k)));
        }
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(format!("repo={}", encode_segment(r)));
        }
        if let Some(pl) = platform.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(format!("platform={}", encode_segment(pl)));
        }
        let url = format!(
            "{}/{}/artifacts?{}",
            self.base_url,
            encode_segment(cache),
            params.join("&")
        );
        let hdrs = self.extra_headers();
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        let arr = val
            .get("artifacts")
            .and_then(|v| v.as_array())
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(arr.iter().map(|a| parse_artifact_value(cache, a)).collect())
    }

    pub async fn patch_artifact(
        &self,
        cache: &str,
        req: &PatchArtifactReq,
    ) -> BffResult<ArtifactEntry> {
        let clean = req.path.trim().trim_start_matches('/');
        if !validate_cache_name(cache) || !validate_rel_path(clean) {
            return Err(BffError::bad_request("invalid cache or artifact path"));
        }
        let mut payload = serde_json::Map::new();
        if let Some(ref kind) = req.kind {
            payload.insert("kind".to_owned(), serde_json::json!(kind));
        }
        if let Some(ref platform) = req.platform {
            payload.insert("platform".to_owned(), serde_json::json!(platform));
        }
        if let Some(ref ct) = req.content_type {
            payload.insert("content_type".to_owned(), serde_json::json!(ct));
        }
        if let Some(ref ttl) = req.ttl {
            payload.insert("ttl".to_owned(), serde_json::json!(ttl));
        }
        if let Some(immutable) = req.immutable {
            payload.insert("immutable".to_owned(), serde_json::json!(immutable));
        }
        if let Some(yanked) = req.yanked {
            payload.insert("yanked".to_owned(), serde_json::json!(yanked));
        }
        if let Some(ref reason) = req.yank_reason {
            payload.insert("yank_reason".to_owned(), serde_json::json!(reason));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/artifacts/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(clean)
        );
        let body = serde_json::Value::Object(payload);
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(parse_artifact_value(cache, &val))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_artifact(
        &self,
        cache: &str,
        path: &str,
        content_type: Option<&str>,
        kind: Option<&str>,
        platform: Option<&str>,
        ttl: Option<&str>,
        immutable: bool,
        body: Bytes,
    ) -> BffResult<ActionResult> {
        let clean = path.trim().trim_start_matches('/');
        if !validate_cache_name(cache) || !validate_rel_path(clean) {
            return Err(BffError::bad_request("invalid cache or artifact path"));
        }
        let url = format!(
            "{}/{}/files/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(clean)
        );
        let ct = content_type
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("application/octet-stream");
        for attempt in 0..2 {
            let mut req = self
                .http
                .put(&url)
                .header(header::CONTENT_TYPE, ct)
                .body(body.clone());
            if let Some(tok) = self.token.get() {
                req = req.bearer_auth(tok);
            }
            if let Some(ref h) = self.host_header {
                req = req.header("host", h.as_str());
            }
            if let Some(k) = kind.filter(|s| !s.trim().is_empty()) {
                req = req.header("x-bank-kind", k.trim());
            }
            if let Some(pl) = platform.filter(|s| !s.trim().is_empty()) {
                req = req.header("x-bank-platform", pl.trim());
            }
            if let Some(t) = ttl.filter(|s| !s.trim().is_empty()) {
                req = req.header("x-bank-ttl", t.trim());
            }
            if immutable {
                req = req.header("x-bank-immutable", "true");
            }
            let resp = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("artifact upload failed: {e}")))?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if status == StatusCode::UNAUTHORIZED && attempt == 0 && self.token.path().is_some() {
                self.token.reload();
                continue;
            }
            if !status.is_success() {
                return Err(BffError::from_upstream_response(status, &text));
            }
            self.cache.invalidate("bank:overview").await;
            return Ok(ActionResult {
                ok: true,
                message: format!("uploaded {clean}"),
                redirect: None,
            });
        }
        Err(BffError::unauthorized("upstream rejected credentials"))
    }

    pub async fn delete_artifact(&self, cache: &str, path: &str) -> BffResult<ActionResult> {
        let clean = path.trim().trim_start_matches('/');
        if !validate_cache_name(cache) || !validate_rel_path(clean) {
            return Err(BffError::bad_request("invalid cache or artifact path"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/{}/files/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(clean)
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted {clean}"),
            redirect: None,
        })
    }

    pub async fn list_cache_releases(&self, cache: &str) -> BffResult<Vec<ReleaseRepoView>> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let repos_url = format!(
            "{}/api/v1/caches/{}/releases?limit=100",
            self.base_url,
            encode_segment(cache)
        );
        let list_val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::GET,
            &repos_url,
            None,
            &hdrs,
        )
        .await?;
        let repos: Vec<String> = list_val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.get("repo").and_then(|r| r.as_str()).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        let views: Vec<ReleaseRepoView> = stream::iter(repos)
            .map(|repo| {
                let hdrs = hdrs.clone();
                async move {
                    let detail_url = format!(
                        "{}/{}/releases/{}",
                        self.base_url,
                        encode_segment(cache),
                        encode_path_segments(&repo)
                    );
                    let versions_url = format!(
                        "{}/api/v1/caches/{}/releases/{}/versions",
                        self.base_url,
                        encode_segment(cache),
                        encode_path_segments(&repo)
                    );
                    let (detail_res, versions_res) = tokio::join!(
                        send_json_with_token::<serde_json::Value>(
                            &self.http,
                            &self.token,
                            Method::GET,
                            &detail_url,
                            None,
                            &hdrs,
                        ),
                        send_json_with_token::<serde_json::Value>(
                            &self.http,
                            &self.token,
                            Method::GET,
                            &versions_url,
                            None,
                            &hdrs,
                        ),
                    );
                    let Ok(val) = detail_res else {
                        return None;
                    };
                    let refs: Vec<ReleaseChannelRef> =
                        if let Some(arr) = val.get("ref_details").and_then(|v| v.as_array()) {
                            arr.iter()
                                .map(|r| ReleaseChannelRef {
                                    channel: r
                                        .get("channel")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                    target: r
                                        .get("target")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                    updated_by: r
                                        .get("updated_by")
                                        .and_then(|v| v.as_str())
                                        .map(str::to_owned),
                                    updated_at: r
                                        .get("updated_at")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                })
                                .collect()
                        } else if let Some(obj) = val.get("refs").and_then(|v| v.as_object()) {
                            obj.iter()
                                .map(|(ch, tgt)| ReleaseChannelRef {
                                    channel: ch.clone(),
                                    target: tgt.as_str().unwrap_or("").to_owned(),
                                    updated_by: None,
                                    updated_at: String::new(),
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };

                    let mut releases: BTreeMap<String, Vec<ReleaseAsset>> = BTreeMap::new();
                    if let Some(rel_obj) = val.get("releases").and_then(|v| v.as_object()) {
                        for (tag, arr_val) in rel_obj {
                            let mut assets = Vec::new();
                            if let Some(arr) = arr_val.as_array() {
                                for a in arr {
                                    let name = a
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_owned();
                                    assets.push(ReleaseAsset {
                                        tag: tag.clone(),
                                        path: format!("releases/{repo}/{tag}/{name}"),
                                        name,
                                        url: a
                                            .get("url")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        sha256: a
                                            .get("sha256")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        blake3: a
                                            .get("blake3")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        size_bytes: a
                                            .get("size")
                                            .or_else(|| a.get("size_bytes"))
                                            .and_then(|v| v.as_u64())
                                            .unwrap_or(0),
                                        content_type: a
                                            .get("content_type")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        platform: a
                                            .get("platform")
                                            .and_then(|v| v.as_str())
                                            .map(str::to_owned),
                                        signature: a
                                            .get("signature")
                                            .and_then(|v| v.as_str())
                                            .map(str::to_owned),
                                        immutable: a
                                            .get("immutable")
                                            .and_then(|v| v.as_bool())
                                            .unwrap_or(true),
                                        created_at: a
                                            .get("created_at")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_owned(),
                                        download_count: a
                                            .get("download_count")
                                            .and_then(|v| v.as_u64())
                                            .unwrap_or(0),
                                        yanked: a
                                            .get("yanked")
                                            .and_then(|v| v.as_bool())
                                            .unwrap_or(false),
                                        yank_reason: a
                                            .get("yank_reason")
                                            .and_then(|v| v.as_str())
                                            .map(str::to_owned),
                                        verified: a
                                            .get("verified")
                                            .and_then(|v| v.as_bool())
                                            .unwrap_or(false),
                                    });
                                }
                            }
                            releases.insert(tag.clone(), assets);
                        }
                    }

                    let versions: Vec<ReleaseVersionSummary> = versions_res
                        .ok()
                        .and_then(|v| v.get("versions").and_then(|a| a.as_array()).cloned())
                        .map(|arr| {
                            arr.iter()
                                .map(|ver| ReleaseVersionSummary {
                                    version: ver
                                        .get("version")
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                    channels: ver
                                        .get("channels")
                                        .and_then(|x| x.as_array())
                                        .map(|ca| {
                                            ca.iter()
                                                .filter_map(|c| c.as_str().map(str::to_owned))
                                                .collect()
                                        })
                                        .unwrap_or_default(),
                                    asset_count: ver
                                        .get("asset_count")
                                        .and_then(|x| x.as_u64())
                                        .unwrap_or(0),
                                    total_bytes: ver
                                        .get("total_bytes")
                                        .and_then(|x| x.as_u64())
                                        .unwrap_or(0),
                                    download_count: ver
                                        .get("download_count")
                                        .and_then(|x| x.as_u64())
                                        .unwrap_or(0),
                                    yanked: ver
                                        .get("yanked")
                                        .and_then(|x| x.as_bool())
                                        .unwrap_or(false),
                                    yanked_count: ver
                                        .get("yanked_count")
                                        .and_then(|x| x.as_u64())
                                        .unwrap_or(0),
                                    created_at: ver
                                        .get("created_at")
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                })
                                .collect()
                        })
                        .unwrap_or_default();

                    Some(ReleaseRepoView {
                        repo,
                        refs,
                        releases,
                        versions,
                    })
                }
            })
            .buffer_unordered(8)
            .filter_map(|opt| async move { opt })
            .collect()
            .await;

        Ok(views)
    }

    pub async fn put_release_ref(
        &self,
        cache: &str,
        req: &PutReleaseRefReq,
    ) -> BffResult<ActionResult> {
        let repo = req.repo.trim();
        let channel = req.channel.trim();
        let target = req.target.trim();
        if !validate_cache_name(cache)
            || !validate_rel_path(repo)
            || !repo.contains('/')
            || !validate_rel_path(channel)
            || channel.contains('/')
            || !validate_rel_path(target)
            || target.contains('/')
        {
            return Err(BffError::bad_request(
                "invalid cache, repo, channel, or target tag",
            ));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/{}/releases/{}/-/refs/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(repo),
            encode_segment(channel)
        );
        let body = serde_json::json!({ "target": target });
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
            message: format!("updated {repo} {channel} -> {target}"),
            redirect: None,
        })
    }

    pub async fn delete_release_ref(
        &self,
        cache: &str,
        repo: &str,
        channel: &str,
    ) -> BffResult<ActionResult> {
        let repo = repo.trim();
        let channel = channel.trim();
        if !validate_cache_name(cache)
            || !validate_rel_path(repo)
            || !repo.contains('/')
            || !validate_rel_path(channel)
            || channel.contains('/')
        {
            return Err(BffError::bad_request("invalid cache, repo, or channel"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/{}/releases/{}/-/refs/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(repo),
            encode_segment(channel)
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted release ref {repo} {channel}"),
            redirect: None,
        })
    }

    pub async fn list_cache_lfs(&self, cache: &str) -> BffResult<LfsCacheListing> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let repos_url = format!(
            "{}/api/v1/caches/{}/lfs/repos?limit=100",
            self.base_url,
            encode_segment(cache)
        );
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::GET,
            &repos_url,
            None,
            &hdrs,
        )
        .await?;
        let repos: Vec<String> = val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        item.get("repository")
                            .and_then(|r| r.as_str())
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let obj_batches: Vec<Vec<LfsObjectEntry>> = stream::iter(repos.clone())
            .map(|repo| {
                let hdrs = hdrs.clone();
                async move {
                    let obj_url = format!(
                        "{}/api/v1/caches/{}/lfs/repos/{}/objects?limit=200",
                        self.base_url,
                        encode_segment(cache),
                        encode_path_segments(&repo)
                    );
                    let Ok(ov) = send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &obj_url,
                        None,
                        &hdrs,
                    )
                    .await
                    else {
                        return Vec::new();
                    };
                    ov.get("items")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|item| LfsObjectEntry {
                                    repo: repo.clone(),
                                    oid: item
                                        .get("oid")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                    size_bytes: item
                                        .get("size")
                                        .and_then(|v| v.as_u64())
                                        .unwrap_or(0),
                                    created_by: item
                                        .get("created_by")
                                        .and_then(|v| v.as_str())
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_owned),
                                    created_at: item
                                        .get("created_at")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_owned(),
                                    download_count: item
                                        .get("download_count")
                                        .and_then(|v| v.as_u64())
                                        .unwrap_or(0),
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;

        let objects: Vec<LfsObjectEntry> = obj_batches.into_iter().flatten().collect();
        let total_bytes = objects.iter().map(|o| o.size_bytes).sum();
        Ok(LfsCacheListing {
            repos,
            objects,
            total_bytes,
        })
    }

    pub async fn delete_lfs_object(
        &self,
        cache: &str,
        repo: &str,
        oid: &str,
    ) -> BffResult<ActionResult> {
        if !validate_cache_name(cache)
            || !validate_rel_path(repo)
            || !repo.contains('/')
            || !is_valid_hex64(oid)
        {
            return Err(BffError::bad_request("invalid cache, LFS repo, or oid"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/lfs/repos/{}/objects/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(repo),
            oid
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted LFS object {}", &oid[..12]),
            redirect: None,
        })
    }

    pub async fn list_upstreams(&self, cache: &str) -> BffResult<Vec<CacheUpstreamItem>> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/upstreams",
            self.base_url,
            encode_segment(cache)
        );
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(parse_upstream_item).collect())
            .unwrap_or_default())
    }

    pub async fn create_upstream(
        &self,
        cache: &str,
        req: &CreateUpstreamReq,
    ) -> BffResult<CacheUpstreamItem> {
        if !validate_cache_name(cache) || req.url.trim().is_empty() {
            return Err(BffError::bad_request("invalid cache or upstream URL"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/upstreams",
            self.base_url,
            encode_segment(cache)
        );
        let body = serde_json::to_value(req)
            .map_err(|e| BffError::bad_request(format!("invalid upstream request: {e}")))?;
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(parse_upstream_item(&val))
    }

    pub async fn update_upstream(
        &self,
        cache: &str,
        id: i64,
        req: &UpdateUpstreamReq,
    ) -> BffResult<CacheUpstreamItem> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/upstreams/{id}",
            self.base_url,
            encode_segment(cache)
        );
        let body = serde_json::to_value(req)
            .map_err(|e| BffError::bad_request(format!("invalid upstream request: {e}")))?;
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::PATCH,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(parse_upstream_item(&val))
    }

    pub async fn delete_upstream(&self, cache: &str, id: i64) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/upstreams/{id}",
            self.base_url,
            encode_segment(cache)
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted upstream #{id}"),
            redirect: None,
        })
    }

    pub async fn prewarm_upstream(
        &self,
        cache: &str,
        id: i64,
        req: &PrewarmUpstreamReq,
    ) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) || req.store_paths.is_empty() {
            return Err(BffError::bad_request("store_paths must not be empty"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/caches/{}/upstreams/{id}/prewarm",
            self.base_url,
            encode_segment(cache)
        );
        let body = serde_json::to_value(req)
            .map_err(|e| BffError::bad_request(format!("invalid prewarm request: {e}")))?;
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        let fetched = val.get("fetched").and_then(|v| v.as_u64()).unwrap_or(0);
        let cached = val
            .get("already_cached")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let failed = val.get("failed").and_then(|v| v.as_u64()).unwrap_or(0);
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!(
                "prewarm complete: {fetched} fetched, {cached} cached, {failed} failed"
            ),
            redirect: None,
        })
    }

    pub async fn delete_cache(&self, cache: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        let pins = self.fetch_cache_pins(cache).await;
        if !pins.is_empty() {
            return Err(BffError(UiError::new(
                409,
                "conflict",
                "this cache still holds pinned paths; unpin them first",
            )));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/_api/v1/cache-config/{}",
            self.base_url,
            encode_segment(cache)
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted cache {cache}"),
            redirect: None,
        })
    }

    pub async fn put_pin(&self, req: &PutPinReq, _actor: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(&req.cache)
            || !validate_pin_name(&req.name)
            || !validate_store_path(&req.store_path)
        {
            return Err(BffError::bad_request("bad pin name or store path"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/{}/-/pins/{}",
            self.base_url,
            encode_segment(&req.cache),
            encode_segment(&req.name)
        );
        let body = serde_json::json!({ "storePath": req.store_path });
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::PUT,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("pinned {}", req.name),
            redirect: None,
        })
    }

    pub async fn delete_pin(&self, cache: Option<&str>, name: &str) -> BffResult<ActionResult> {
        if !validate_pin_name(name) {
            return Err(BffError::bad_request("invalid pin name"));
        }
        let hdrs = self.extra_headers();
        if let Some(c) = cache {
            if !validate_cache_name(c) {
                return Err(BffError::bad_request("invalid cache name"));
            }
            let url = format!(
                "{}/{}/-/pins/{}",
                self.base_url,
                encode_segment(c),
                encode_segment(name)
            );
            let _ =
                send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
                    .await?;
            self.delete_legacy_pin_record(Some(c), name);
        } else {
            let caches = self.list_caches(false).await?;
            for c in caches {
                let pins = self.fetch_cache_pins(&c.name).await;
                if pins.iter().any(|p| p.name == name) {
                    let url = format!(
                        "{}/{}/-/pins/{}",
                        self.base_url,
                        encode_segment(&c.name),
                        encode_segment(name)
                    );
                    let _ = send_text_with_token(
                        &self.http,
                        &self.token,
                        Method::DELETE,
                        &url,
                        None,
                        &hdrs,
                    )
                    .await?;
                }
            }
            self.delete_legacy_pin_record(None, name);
        }
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("unpinned {name}"),
            redirect: None,
        })
    }

    pub async fn list_tokens(&self, cache_filter: Option<&str>) -> BffResult<Vec<IssuedToken>> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/tokens?limit=200", self.base_url);
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        let arr = val
            .get("items")
            .and_then(|v| v.as_array())
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();
        let mut tokens: Vec<IssuedToken> = arr
            .iter()
            .map(|t| parse_token_item(t, parse_token_label, derive_validity))
            .collect();
        if let Some(c) = cache_filter.filter(|s| !s.is_empty()) {
            tokens.retain(|t| t.cache == c);
        }
        Ok(tokens)
    }

    pub async fn create_token(
        &self,
        req: &CreateBankTokenReq,
        actor: &str,
    ) -> BffResult<CreatedBankToken> {
        if req.cache != "*" && !validate_cache_name(&req.cache) {
            return Err(BffError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        if !validate_token_subject(&req.sub) {
            return Err(BffError::bad_request("token names are a-z, 0-9, _ and -"));
        }
        if !validate_validity(&req.validity) {
            return Err(BffError::bad_request(
                "validity must be a duration such as 12h, 30d, 1y",
            ));
        }
        let low_access = req.access.trim().to_ascii_lowercase();
        let is_admin_tok = low_access == "admin";
        let is_delete = is_admin_tok || low_access == "delete" || low_access.contains("delete");
        let is_push = is_delete || low_access == "push" || low_access == "pull and push";
        let access_label = if is_admin_tok {
            "admin"
        } else if is_delete {
            "pull, push, delete"
        } else if is_push {
            "pull and push"
        } else {
            "pull"
        };
        let label = format!(
            "{}:{}:{}:{}",
            req.cache,
            access_label,
            req.validity.trim(),
            actor
        );
        let mut caches = serde_json::Map::new();
        caches.insert(
            req.cache.clone(),
            serde_json::json!({
                "read": true,
                "write": is_push,
                "delete": is_delete,
            }),
        );
        let mut body = serde_json::json!({
            "sub": req.sub,
            "name": label,
            "validity": req.validity.trim(),
            "admin": is_admin_tok,
            "caches": caches,
        });
        let alg_clean = req.alg.as_deref().map(str::trim).unwrap_or("");
        if !alg_clean.is_empty() {
            let normalized = match alg_clean.to_ascii_lowercase().as_str() {
                "hs512" => "hs512",
                "mldsa65" | "ml-dsa-65" => "mldsa65",
                _ => return Err(BffError::bad_request("unsupported signing algorithm")),
            };
            body["alg"] = serde_json::json!(normalized);
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/tokens", self.base_url);
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;

        Ok(CreatedBankToken {
            id: val
                .get("jti")
                .or_else(|| val.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("tok")
                .to_owned(),
            token: val
                .get("token")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            sub: req.sub.clone(),
            cache: req.cache.clone(),
            access: access_label.to_owned(),
        })
    }

    pub async fn revoke_token(&self, id: &str) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/tokens/{}", self.base_url, encode_segment(id));
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("token {id} revoked"),
            redirect: None,
        })
    }

    pub async fn rotate_token(
        &self,
        id: &str,
        req: &RotateBankTokenReq,
    ) -> BffResult<CreatedBankToken> {
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/api/v1/tokens/{}/rotate",
            self.base_url,
            encode_segment(id)
        );
        let body = serde_json::to_value(req)
            .map_err(|e| BffError::bad_request(format!("invalid rotate request: {e}")))?;
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        let parsed = parse_token_item(&val, parse_token_label, derive_validity);
        self.cache.invalidate("bank:overview").await;
        Ok(CreatedBankToken {
            id: val
                .get("jti")
                .and_then(|v| v.as_str())
                .unwrap_or(&parsed.id)
                .to_owned(),
            token: val
                .get("token")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            sub: parsed.sub,
            cache: parsed.cache,
            access: parsed.access,
        })
    }

    pub async fn revoke_external_jti(&self, req: &RevokeJtiReq) -> BffResult<ActionResult> {
        let jti = req.jti.trim();
        if jti.is_empty() || jti.len() > 256 || jti.chars().any(char::is_control) {
            return Err(BffError::bad_request("invalid JTI"));
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/internal/revocations", self.base_url);
        let mut payload = serde_json::json!({
            "jti": jti,
            "revoked": true,
        });
        if let Some(sub) = req
            .subject
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            payload["subject"] = serde_json::json!(sub);
        }
        if let Some(exp) = req.expires_at {
            payload["expires_at"] = serde_json::json!(exp);
        }
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&payload),
            &hdrs,
        )
        .await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("revoked external JTI {jti}"),
            redirect: None,
        })
    }

    async fn resolve_prune_targets(&self, cache_name: Option<&str>) -> BffResult<Vec<String>> {
        if let Some(c) = cache_name {
            if !validate_cache_name(c) {
                return Err(BffError::bad_request("invalid cache name"));
            }
            return Ok(vec![c.to_owned()]);
        }
        let caches = self.list_caches(false).await?;
        Ok(caches
            .into_iter()
            .filter(|c| c.pruned)
            .map(|c| c.name)
            .collect())
    }

    pub async fn preview_prune(&self, cache_name: Option<&str>) -> BffResult<PrunePreviewResult> {
        let targets = self.resolve_prune_targets(cache_name).await?;
        let hdrs = self.extra_headers();
        let mut count = 0usize;
        let mut reclaimable_bytes = 0u64;
        let mut samples = Vec::new();

        for target in targets {
            let url = format!(
                "{}/api/v1/caches/{}/prune",
                self.base_url,
                encode_segment(&target)
            );
            let body = serde_json::json!({
                "dry_run": true,
                "min_age_hours": 24,
            });
            let val: serde_json::Value = send_json_with_token(
                &self.http,
                &self.token,
                Method::POST,
                &url,
                Some(&body),
                &hdrs,
            )
            .await?;
            count += val
                .get("pruned_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            reclaimable_bytes = reclaimable_bytes.saturating_add(
                val.get("bytes_reclaimed")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            );
            if let Some(paths) = val.get("pruned_paths").and_then(|v| v.as_array()) {
                for sp in paths.iter().filter_map(|p| p.as_str()).take(25) {
                    samples.push(PruneSamplePath {
                        cache: target.clone(),
                        store_path: sp.to_owned(),
                        nar_size_bytes: 0,
                        created_at: String::new(),
                    });
                }
            }
        }
        samples.truncate(25);
        Ok(PrunePreviewResult {
            cache: cache_name.map(str::to_owned),
            count,
            reclaimable_bytes,
            sample_paths: samples,
        })
    }

    pub async fn prune_unpinned(&self, cache_name: Option<&str>) -> BffResult<usize> {
        let targets = self.resolve_prune_targets(cache_name).await?;
        let hdrs = self.extra_headers();
        let mut deleted = 0usize;

        for target in targets {
            let url = format!(
                "{}/api/v1/caches/{}/prune",
                self.base_url,
                encode_segment(&target)
            );
            let body = serde_json::json!({
                "dry_run": false,
                "min_age_hours": 24,
            });
            let val: serde_json::Value = send_json_with_token(
                &self.http,
                &self.token,
                Method::POST,
                &url,
                Some(&body),
                &hdrs,
            )
            .await?;
            deleted += val
                .get("pruned_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
        }

        self.cache.invalidate("bank:overview").await;
        Ok(deleted)
    }

    pub async fn preview_gc(&self, cache: Option<&str>) -> BffResult<GcRunEntry> {
        if let Some(c) = cache
            && !validate_cache_name(c)
        {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/gc", self.base_url);
        let body = serde_json::json!({
            "dry_run": true,
            "cache": cache,
        });
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(parse_gc_run(&val))
    }

    pub async fn list_gc_runs(&self, limit: usize) -> BffResult<Vec<GcRunEntry>> {
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/gc/runs?limit={}", self.base_url, limit.min(200));
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        Ok(val
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(parse_gc_run).collect())
            .unwrap_or_default())
    }

    pub async fn run_gc(&self) -> BffResult<String> {
        if self
            .gc_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Ok("garbage collection already running".to_owned());
        }
        let _guard = GcRunningGuard(&self.gc_running);
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/gc", self.base_url);
        let body = serde_json::json!({ "dry_run": false });
        let val: serde_json::Value = match send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await
        {
            Ok(v) => v,
            Err(err) => {
                let msg = format!("failed: {}", err.0.message);
                *self.gc_last.lock().unwrap_or_else(|e| e.into_inner()) = msg;
                self.cache.invalidate("bank:overview").await;
                return Err(err);
            }
        };
        let run = parse_gc_run(&val);
        let msg = format!(
            "GC complete: {} objects, {} blobs, {} chunks deleted ({} bytes reclaimed)",
            run.objects_deleted, run.blobs_deleted, run.chunks_deleted, run.bytes_reclaimed
        );
        *self.gc_last.lock().unwrap_or_else(|e| e.into_inner()) = msg.clone();
        self.cache.invalidate("bank:overview").await;
        Ok(msg)
    }

    pub async fn trigger_gc(&self) -> BffResult<ActionResult> {
        let msg = self.run_gc().await?;
        Ok(ActionResult {
            ok: true,
            message: msg,
            redirect: None,
        })
    }

    pub async fn gc_all(&self) -> BffResult<ActionResult> {
        let pruned = self.prune_unpinned(None).await?;
        let msg = self.run_gc().await?;
        Ok(ActionResult {
            ok: true,
            message: format!("pruned {pruned} build(s) · {msg}"),
            redirect: None,
        })
    }

    pub async fn list_ssh_keys(&self) -> BffResult<Vec<SshKeyItem>> {
        let hdrs = self.extra_headers();
        proxy_list_ssh_keys_with_query(
            &self.http,
            &self.token,
            &self.base_url,
            Some("subject=all"),
            &hdrs,
        )
        .await
    }

    pub async fn add_ssh_key(&self, req: &CreateSshKeyReq) -> BffResult<SshKeyItem> {
        let hdrs = self.extra_headers();
        let body = serde_json::json!({
            "name": req.title,
            "public_key": req.public_key,
        });
        proxy_add_ssh_key_body(
            &self.http,
            &self.token,
            &self.base_url,
            &req.title,
            &req.public_key,
            &body,
            &hdrs,
        )
        .await
    }

    pub async fn delete_ssh_key(&self, id: &str) -> BffResult<()> {
        let hdrs = self.extra_headers();
        proxy_delete_ssh_key(&self.http, &self.token, &self.base_url, id, &hdrs).await
    }

    pub async fn list_bank_ssh_keys(&self, id: &Identity) -> BffResult<Vec<BankSshKeyItem>> {
        let hdrs = self.extra_headers();
        let query = if id.is_admin_for("bank") {
            "subject=all".to_owned()
        } else if let Some(user) = id.user.as_deref() {
            format!("subject={}", encode_segment(user))
        } else {
            String::new()
        };
        let url = if query.is_empty() {
            format!("{}/api/v1/auth/ssh-keys", self.base_url)
        } else {
            format!("{}/api/v1/auth/ssh-keys?{query}", self.base_url)
        };
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await?;
        let arr = val
            .get("ssh_keys")
            .or_else(|| val.get("keys"))
            .and_then(|v| v.as_array())
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .map(|item| BankSshKeyItem {
                id: item
                    .get("id")
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                name: item
                    .get("name")
                    .or_else(|| item.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("key")
                    .to_owned(),
                fingerprint: item
                    .get("fingerprint")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                subject: item
                    .get("subject")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                admin: item.get("admin").and_then(|v| v.as_bool()).unwrap_or(false),
                created_at: item
                    .get("created_at")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
            })
            .collect())
    }

    pub async fn add_bank_ssh_key(&self, req: &CreateBankSshKeyReq) -> BffResult<BankSshKeyItem> {
        let name = req.name.trim();
        let pubkey = req.public_key.trim();
        if name.is_empty() || pubkey.is_empty() {
            return Err(BffError::bad_request("name and public key are required"));
        }
        let hdrs = self.extra_headers();
        let url = format!("{}/api/v1/auth/ssh-keys", self.base_url);
        let mut body = serde_json::json!({
            "name": name,
            "public_key": pubkey,
        });
        if let Some(admin) = req.admin {
            body["admin"] = serde_json::json!(admin);
        }
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &hdrs,
        )
        .await?;
        Ok(BankSshKeyItem {
            id: val
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("new")
                .to_owned(),
            name: val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(name)
                .to_owned(),
            fingerprint: val
                .get("fingerprint")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            subject: val
                .get("subject")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            admin: val
                .get("admin")
                .and_then(|v| v.as_bool())
                .unwrap_or(req.admin.unwrap_or(false)),
            created_at: val
                .get("created_at")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
        })
    }
}

fn retention_state_key(state: PathRetentionState) -> &'static str {
    match state {
        PathRetentionState::Pinned => "pinned",
        PathRetentionState::Needed => "needed",
        PathRetentionState::Kept => "kept",
        PathRetentionState::Unpinned => "unpinned",
        PathRetentionState::New => "new",
    }
}

fn validate_token_subject(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.is_empty() || b.len() > 32 {
        return false;
    }
    (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn mask_secret(secret: &str) -> String {
    if secret.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 4 {
        "••••".to_owned()
    } else {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("••••••••{tail}")
    }
}

fn normalize_access_label(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    if low == "admin" {
        "admin".to_owned()
    } else if low == "delete" || low.contains("delete") {
        "pull, push, delete".to_owned()
    } else if low == "push" || low == "pull and push" {
        "pull and push".to_owned()
    } else if low.is_empty() {
        "pull".to_owned()
    } else {
        low
    }
}

pub(crate) fn parse_token_label(raw: &str) -> (String, String, String, String) {
    let parts: Vec<&str> = raw.split(':').collect();
    match parts.as_slice() {
        [cache, access, validity, by, ..] => (
            (*cache).to_owned(),
            normalize_access_label(access),
            (*validity).to_owned(),
            (*by).to_owned(),
        ),
        [cache, access, validity] => (
            (*cache).to_owned(),
            normalize_access_label(access),
            (*validity).to_owned(),
            String::new(),
        ),
        [cache, access] => (
            (*cache).to_owned(),
            normalize_access_label(access),
            String::new(),
            String::new(),
        ),
        _ => (
            "*".to_owned(),
            "pull".to_owned(),
            String::new(),
            String::new(),
        ),
    }
}

fn derive_validity(created_at: &str, expires_at: Option<&str>) -> String {
    let Some(start) = parse_iso_to_epoch(created_at) else {
        return String::new();
    };
    let Some(end) = expires_at.and_then(parse_iso_to_epoch) else {
        return String::new();
    };
    let days = (end - start).max(0) / 86_400;
    if days == 0 {
        String::new()
    } else if (28..=32).contains(&days) {
        "30d".to_owned()
    } else if (360..=370).contains(&days) {
        "1y".to_owned()
    } else if (1820..=1835).contains(&days) {
        "5y".to_owned()
    } else {
        format!("{days}d")
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_backend(addr: std::net::SocketAddr) -> BankBackend {
        BankBackend::new(
            reqwest::Client::new(),
            format!("http://{addr}"),
            None,
            TokenFileLoader::new(None),
            None,
            "bank".to_owned(),
            None,
            None,
            None,
            Some("super-secret-pin-token".to_owned()),
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 16),
        )
    }

    #[test]
    fn token_label_parsing_and_validity_derivation() {
        let (cache, access, validity, by) = parse_token_label("*:pull and push:1y:bresilla");
        assert_eq!(cache, "*");
        assert_eq!(access, "pull and push");
        assert_eq!(validity, "1y");
        assert_eq!(by, "bresilla");

        let (cache2, access2, validity2, by2) = parse_token_label("packages:push");
        assert_eq!(cache2, "packages");
        assert_eq!(access2, "pull and push");
        assert_eq!(validity2, "");
        assert_eq!(by2, "");

        assert_eq!(
            derive_validity("2026-01-01T00:00:00Z", Some("2026-01-31T00:00:00Z")),
            "30d"
        );
        assert_eq!(
            derive_validity("2026-01-01T00:00:00Z", Some("2027-01-01T00:00:00Z")),
            "1y"
        );
    }

    #[tokio::test]
    async fn http_v1_control_plane_caches_objects_pins_tokens_gc_oci_lfs_upstreams() {
        let created_cache_body: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let patched_cache_body: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let created_token_body: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let delete_batch_body: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let gc_body: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));

        let ccb = created_cache_body.clone();
        let pcb = patched_cache_body.clone();
        let ctb = created_token_body.clone();
        let dbb = delete_batch_body.clone();
        let gcb = gc_body.clone();

        let root_hash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let root_path = format!("/nix/store/{root_hash}-app-1.0");
        let dep_path = "/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-lib-2.0";
        let root_path_c1 = root_path.clone();
        let root_path_c2 = root_path.clone();
        let root_path_c3 = root_path.clone();
        let root_path_c4 = root_path.clone();

        let app = Router::new()
            .route(
                "/readyz",
                get(|| async { Json(serde_json::json!({"status": "ok", "version": "0.9.0"})) }),
            )
            .route(
                "/metrics",
                get(|| async {
                    "bank_uptime_seconds 3600.0\nbank_http_requests_total{status_class=\"2xx\"} 42\nbank_caches_total 1\nbank_blobs_total 5\nbank_artifacts_total 2\nbank_revoked_tokens_total 1\n"
                }),
            )
            .route(
                "/api/v1/caches",
                get(|| async {
                    Json(serde_json::json!({
                        "caches": [{
                            "name": "bresilla",
                            "public_key": "bresilla:pk1",
                            "is_public": true,
                            "store_dir": "/nix/store",
                            "priority": 40,
                            "retention_period": 86400,
                            "quota_bytes": 1073741824,
                            "object_count": 2,
                            "artifact_count": 1,
                            "oci_repo_count": 1,
                            "lfs_count": 1,
                            "pin_count": 1,
                            "logical_bytes": 14000,
                            "deduplicated_bytes": 4000,
                            "created_at": "2026-12-01T00:00:00Z"
                        }]
                    }))
                }),
            )
            .route(
                "/api/v1/caches/{cache}/restore",
                post(|| async { Json(serde_json::json!({"name": "bresilla", "restored": true})) }),
            )
            .route(
                "/api/v1/stats",
                get(move || {
                    let rp = root_path_c1.clone();
                    async move {
                        Json(serde_json::json!({
                            "cache_count": 1,
                            "logical_bytes": 18000,
                            "nar_logical_bytes": 14000,
                            "blob_logical_bytes": 4000,
                            "unique_chunk_bytes": 4000,
                            "valid_chunks": 10,
                            "deleted_chunks": 2,
                            "dedup_ratio": 4.5,
                            "counts": {"objects": 2, "artifacts": 1, "oci_repos": 1, "lfs_objects": 1, "pins": 1},
                            "top_objects": [{
                                "cache": "bresilla",
                                "store_path": rp,
                                "store_path_hash": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                                "nar_size": 10000,
                                "download_count": 7
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/caches/{cache}/pins",
                get(move || {
                    let rp = root_path_c2.clone();
                    async move {
                        Json(serde_json::json!({
                            "items": [{
                                "name": "app-x86_64-linux",
                                "store_path": rp,
                                "updated_by": "ci",
                                "updated_at": "2026-12-12T00:00:00Z",
                                "object_exists": true,
                                "nar_size": 10000,
                                "broken": false
                            }],
                            "total": 1
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/caches/{cache}/objects",
                get(move || {
                    let rp = root_path_c3.clone();
                    async move {
                        Json(serde_json::json!({
                            "items": [{
                                "store_path": rp,
                                "store_path_hash": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                                "nar_hash": "sha256:1111",
                                "nar_size": 10000,
                                "compression": "zstd",
                                "system": "x86_64-linux",
                                "created_at": "2026-12-12T00:00:00Z",
                                "download_count": 7,
                                "pinned": true,
                                "pins": ["app-x86_64-linux"]
                            }],
                            "total": 1,
                            "limit": 100,
                            "offset": 0
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/caches/{cache}/objects/{hash}",
                get(move || {
                    let rp = root_path_c4.clone();
                    async move {
                        Json(serde_json::json!({
                            "store_path": rp,
                            "store_path_hash": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                            "nar_hash": "sha256:1111",
                            "nar_size": 10000,
                            "file_size": 2500,
                            "compression": "zstd",
                            "chunk_count": 2,
                            "chunk_sharing_count": 1,
                            "system": "x86_64-linux",
                            "deriver": "/nix/store/xxx.drv",
                            "sigs": ["bresilla:sig"],
                            "references": [dep_path],
                            "referrers": [],
                            "closure_count": 2,
                            "closure_size_bytes": 14000,
                            "pins": ["app-x86_64-linux"],
                            "download_count": 7,
                            "created_at": "2026-12-12T00:00:00Z"
                        }))
                    }
                })
                .delete(|| async { Json(serde_json::json!({"deleted": true})) }),
            )
            .route(
                "/api/v1/caches/{cache}/objects/delete-batch",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = dbb.clone();
                    async move {
                        *cap.lock().unwrap() = Some(body);
                        Json(serde_json::json!({
                            "deleted": ["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"],
                            "deleted_count": 1,
                            "skipped_pinned": ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"],
                            "not_found": []
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/caches/{cache}/prune",
                post(|| async {
                    Json(serde_json::json!({
                        "dry_run": true,
                        "pruned_count": 3,
                        "bytes_reclaimed": 12000,
                        "pinned_kept_count": 2,
                        "pruned_paths": ["/nix/store/cccccccccccccccccccccccccccccccc-old-1.0"]
                    }))
                }),
            )
            .route(
                "/bresilla/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.narinfo",
                get(|| async { "StorePath: /nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-app-1.0\nNarSize: 10000\n" }),
            )
            .route(
                "/bresilla/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.ls",
                get(|| async { Json(serde_json::json!({"version": 1, "root": {"type": "directory", "entries": {}}})) }),
            )
            .route(
                "/_api/v1/cache-config/{name}",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = ccb.clone();
                    async move {
                        *cap.lock().unwrap() = Some(body);
                        StatusCode::CREATED
                    }
                })
                .patch(move |Json(body): Json<serde_json::Value>| {
                    let cap = pcb.clone();
                    async move {
                        *cap.lock().unwrap() = Some(body);
                        StatusCode::OK
                    }
                }),
            )
            .route(
                "/api/v1/tokens",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [{
                            "jti": "jti-1",
                            "name": "bresilla:pull and push:1y:admin",
                            "subject": "ci",
                            "alg": "mldsa65",
                            "permissions": {"admin": false, "caches": {"bresilla": {"read": true, "write": true}}},
                            "created_by": "admin",
                            "created_at": "2026-12-01T00:00:00Z",
                            "expires_at": "2027-12-01T00:00:00Z",
                            "revoked": false
                        }],
                        "total": 1
                    }))
                })
                .post(move |Json(body): Json<serde_json::Value>| {
                    let cap = ctb.clone();
                    async move {
                        *cap.lock().unwrap() = Some(body);
                        (
                            StatusCode::CREATED,
                            Json(serde_json::json!({
                                "jti": "jti-new",
                                "token": "pq.jwt.secret",
                                "sub": "ci",
                                "alg": "mldsa65"
                            })),
                        )
                    }
                }),
            )
            .route(
                "/api/v1/tokens/{jti}",
                delete(|| async { Json(serde_json::json!({"jti": "jti-1", "revoked": true})) }),
            )
            .route(
                "/api/v1/tokens/{jti}/rotate",
                post(|| async {
                    (
                        StatusCode::CREATED,
                        Json(serde_json::json!({
                            "jti": "jti-rot",
                            "replaced_jti": "jti-1",
                            "token": "pq.jwt.rotated",
                            "subject": "ci",
                            "name": "bresilla:pull and push:1y:admin"
                        })),
                    )
                }),
            )
            .route(
                "/api/v1/gc",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = gcb.clone();
                    async move {
                        *cap.lock().unwrap() = Some(body);
                        Json(serde_json::json!({
                            "id": 7,
                            "started_at": "2026-12-12T10:00:00Z",
                            "finished_at": "2026-12-12T10:00:02Z",
                            "dry_run": false,
                            "objects_deleted": 3,
                            "blobs_deleted": 1,
                            "chunks_deleted": 5,
                            "bytes_reclaimed": 8192,
                            "status": "ok"
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/gc/runs",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [{
                            "id": 7,
                            "started_at": "2026-12-12T10:00:00Z",
                            "finished_at": "2026-12-12T10:00:02Z",
                            "dry_run": false,
                            "objects_deleted": 3,
                            "blobs_deleted": 1,
                            "chunks_deleted": 5,
                            "bytes_reclaimed": 8192,
                            "status": "ok"
                        }],
                        "total": 1
                    }))
                }),
            )
            .route(
                "/bresilla/artifacts",
                get(|| async {
                    Json(serde_json::json!({
                        "artifacts": [{
                            "path": "ci/build.tar.zst",
                            "kind": "ci",
                            "sha256": "aaaa",
                            "blake3": "bbbb",
                            "size": 2048,
                            "content_type": "application/zstd",
                            "immutable": true,
                            "download_count": 4,
                            "yanked": false,
                            "created_at": "2026-12-10T10:00:00Z"
                        }]
                    }))
                }),
            )
            .route(
                "/api/v1/caches/{cache}/artifacts/{*path}",
                patch(|| async {
                    Json(serde_json::json!({
                        "path": "ci/build.tar.zst",
                        "kind": "ci",
                        "size": 2048,
                        "yanked": true,
                        "yank_reason": "superseded"
                    }))
                }),
            )
            .route(
                "/api/v1/caches/{cache}/releases",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [{"repo": "bresilla/halo", "asset_count": 1, "total_bytes": 1024}],
                        "total": 1
                    }))
                }),
            )
            .route(
                "/api/v1/caches/{cache}/releases/{*rest}",
                get(|| async {
                    Json(serde_json::json!({
                        "repo": "bresilla/halo",
                        "versions": [{
                            "version": "v1.0.0",
                            "channels": ["latest"],
                            "asset_count": 1,
                            "total_bytes": 1024,
                            "download_count": 9,
                            "yanked": false,
                            "yanked_count": 0,
                            "created_at": "2026-12-10T00:00:00Z"
                        }]
                    }))
                }),
            )
            .route(
                "/bresilla/releases/{*rest}",
                get(|| async {
                    Json(serde_json::json!({
                        "repo": "bresilla/halo",
                        "refs": {"latest": "v1.0.0"},
                        "ref_details": [{
                            "channel": "latest",
                            "target": "v1.0.0",
                            "updated_by": "ci",
                            "updated_at": "2026-12-10T00:00:00Z"
                        }],
                        "releases": {
                            "v1.0.0": [{
                                "tag": "v1.0.0",
                                "name": "halo.tar.zst",
                                "size": 1024,
                                "sha256": "1111",
                                "blake3": "2222",
                                "verified": true,
                                "download_count": 9
                            }]
                        }
                    }))
                })
                .delete(|| async { StatusCode::NO_CONTENT }),
            )
            .route(
                "/api/v1/caches/{cache}/oci/repos",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [{
                            "repository": "bresilla/halo",
                            "tag_count": 1,
                            "manifest_count": 1,
                            "total_size_bytes": 4608,
                            "total_downloads": 3,
                            "last_pushed_at": "2026-12-12T00:00:00Z"
                        }],
                        "total": 1
                    }))
                }),
            )
            .route(
                "/api/v1/caches/{cache}/oci/repos/{*rest}",
                get(|AxumPath((_, rest)): AxumPath<(String, String)>| async move {
                    if rest.ends_with("/manifests") {
                        Json(serde_json::json!({
                            "items": [{
                                "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                                "media_type": "application/vnd.oci.image.manifest.v1+json",
                                "size": 512,
                                "tags": ["latest"],
                                "created_at": "2026-12-12T00:00:00Z"
                            }],
                            "total": 1
                        }))
                    } else if rest.contains("/attestations/") {
                        Json(serde_json::json!({
                            "attestations": [{
                                "referrer_digest": "sha256:aaaa",
                                "artifact_type": "application/vnd.in-toto+json",
                                "verified": true,
                                "verification_status": "verified",
                                "verification_detail": "verified ML-DSA-65"
                            }]
                        }))
                    } else {
                        Json(serde_json::json!({
                            "repository": "bresilla/halo",
                            "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                            "media_type": "application/vnd.oci.image.manifest.v1+json",
                            "download_count": 3,
                            "referrers": [{
                                "digest": "sha256:aaaa",
                                "media_type": "application/vnd.oci.image.manifest.v1+json",
                                "artifact_type": "application/vnd.in-toto+json",
                                "size": 256,
                                "annotations": {}
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/caches/{cache}/lfs/repos",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [{
                            "repository": "bresilla/assets",
                            "object_count": 1,
                            "total_size_bytes": 4096
                        }],
                        "total": 1
                    }))
                }),
            )
            .route(
                "/api/v1/caches/{cache}/lfs/repos/{*rest}",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [{
                            "oid": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                            "size": 4096,
                            "created_by": "bresilla",
                            "created_at": "2026-12-12T00:00:00Z",
                            "download_count": 2
                        }],
                        "total": 1
                    }))
                })
                .delete(|| async { StatusCode::NO_CONTENT }),
            )
            .route(
                "/api/v1/caches/{cache}/upstreams",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [{
                            "id": 1,
                            "url": "https://cache.nixos.org",
                            "public_keys": ["cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY="],
                            "priority": 40,
                            "enabled": true,
                            "pull_through": true,
                            "mirror_mode": "pull_through",
                            "hits": 12,
                            "misses": 3,
                            "errors": 0,
                            "created_at": "2026-12-12T00:00:00Z"
                        }],
                        "total": 1
                    }))
                })
                .post(|| async {
                    (
                        StatusCode::CREATED,
                        Json(serde_json::json!({
                            "id": 2,
                            "url": "https://nix-community.cachix.org",
                            "public_keys": [],
                            "priority": 50,
                            "enabled": true,
                            "pull_through": true,
                            "mirror_mode": "pull_through",
                            "created_at": "2026-12-12T00:00:00Z"
                        })),
                    )
                }),
            )
            .route(
                "/api/v1/caches/{cache}/upstreams/{id}/prewarm",
                post(|| async {
                    Json(serde_json::json!({"fetched": 2, "already_cached": 1, "failed": 0}))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let backend = test_backend(addr);

        let ov = backend.overview().await.unwrap();
        assert_eq!(ov.caches.len(), 1);
        assert_eq!(ov.caches[0].quota_bytes, Some(1_073_741_824));
        assert_eq!(ov.caches[0].release_count, 1);
        assert_eq!(ov.pins.len(), 1);
        assert_eq!(ov.oci_repos.len(), 1);
        assert_eq!(ov.artifacts.len(), 1);
        assert_eq!(ov.artifacts[0].download_count, 4);
        assert_eq!(ov.lfs.total_bytes, 4096);
        assert_eq!(ov.storage.valid_chunks, 10);
        assert_eq!(ov.storage.deleted_chunks, 2);

        let detail = backend
            .get_path_detail("bresilla", &root_path, true)
            .await
            .unwrap();
        assert_eq!(detail.closure_count, 2);
        assert_eq!(detail.closure_size_bytes, 14000);
        assert_eq!(detail.download_count, 7);
        assert!(detail.raw_narinfo.unwrap().contains("NarSize: 10000"));

        let ls = backend.get_nar_ls("bresilla", root_hash).await.unwrap();
        assert_eq!(ls["version"], 1);

        let batch = backend
            .bulk_delete_paths("bresilla", &[root_path.clone(), dep_path.to_owned()])
            .await
            .unwrap();
        assert!(batch.message.contains("deleted 1 path(s); skipped 1"));
        assert!(delete_batch_body.lock().unwrap().is_some());

        let prev = backend.preview_prune(Some("bresilla")).await.unwrap();
        assert_eq!(prev.count, 3);
        assert_eq!(prev.reclaimable_bytes, 12000);

        backend
            .create_cache(&CreateCacheReq {
                name: "staging".to_owned(),
                is_public: false,
                quota_bytes: Some(500_000_000),
                retention_period: Some(CacheRetentionConfig::Period(604_800)),
            })
            .await
            .unwrap();
        let cb = created_cache_body.lock().unwrap().clone().unwrap();
        assert_eq!(cb["quota_bytes"], 500_000_000);
        assert_eq!(
            cb["retention_period"],
            serde_json::json!({"Period": 604800})
        );

        backend
            .configure_cache(
                "bresilla",
                &UpdateCacheReq {
                    quota_bytes: Some(Some(2_000_000_000)),
                    ..UpdateCacheReq::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            patched_cache_body.lock().unwrap().clone().unwrap()["quota_bytes"],
            2_000_000_000
        );

        let tokens = backend.list_tokens(None).await.unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].alg.as_deref(), Some("mldsa65"));
        assert_eq!(tokens[0].access, "pull and push");

        let created_tok = backend
            .create_token(
                &CreateBankTokenReq {
                    cache: "bresilla".to_owned(),
                    sub: "ci".to_owned(),
                    access: "push".to_owned(),
                    validity: "30d".to_owned(),
                    alg: Some("mldsa65".to_owned()),
                },
                "admin",
            )
            .await
            .unwrap();
        assert_eq!(created_tok.id, "jti-new");
        assert_eq!(
            created_token_body.lock().unwrap().clone().unwrap()["caches"]["bresilla"]["write"],
            true
        );

        let rotated = backend
            .rotate_token("jti-1", &RotateBankTokenReq::default())
            .await
            .unwrap();
        assert_eq!(rotated.id, "jti-rot");

        let gc_res = backend.trigger_gc().await.unwrap();
        assert!(gc_res.message.contains("5 chunks deleted"));
        assert_eq!(gc_body.lock().unwrap().clone().unwrap()["dry_run"], false);

        let patched_art = backend
            .patch_artifact(
                "bresilla",
                &PatchArtifactReq {
                    path: "ci/build.tar.zst".to_owned(),
                    yanked: Some(true),
                    yank_reason: Some(Some("superseded".to_owned())),
                    ..PatchArtifactReq::default()
                },
            )
            .await
            .unwrap();
        assert!(patched_art.yanked);

        let rels = backend.list_cache_releases("bresilla").await.unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].versions.len(), 1);
        assert_eq!(rels[0].versions[0].version, "v1.0.0");
        backend
            .delete_release_ref("bresilla", "bresilla/halo", "latest")
            .await
            .unwrap();

        let oci_list = backend.list_oci("bresilla").await.unwrap();
        assert_eq!(oci_list.repos.len(), 1);
        let oci_insp = backend
            .inspect_oci_manifest("bresilla", "bresilla/halo", "latest")
            .await
            .unwrap();
        assert_eq!(oci_insp.attestations.len(), 1);
        assert!(oci_insp.attestations[0].verified);

        let lfs = backend.list_cache_lfs("bresilla").await.unwrap();
        assert_eq!(lfs.objects.len(), 1);
        backend
            .delete_lfs_object(
                "bresilla",
                "bresilla/assets",
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            )
            .await
            .unwrap();

        let ups = backend.list_upstreams("bresilla").await.unwrap();
        assert_eq!(ups.len(), 1);
        let pre = backend
            .prewarm_upstream(
                "bresilla",
                1,
                &PrewarmUpstreamReq {
                    store_paths: vec![root_path.clone()],
                    include_closure: true,
                },
            )
            .await
            .unwrap();
        assert!(pre.message.contains("2 fetched"));

        let cachix = backend.export_cachix_pins().await.unwrap();
        assert_eq!(cachix.len(), 1);
        assert_eq!(cachix[0].name, "app-x86_64-linux");

        backend.restore_cache("bresilla").await.unwrap();
    }

    #[tokio::test]
    async fn legacy_pins_db_and_json_auto_migrate_to_bank_and_appear_in_overview() {
        use axum::routing::{get, put};
        use std::sync::Arc;

        let dir = std::env::temp_dir().join(format!(
            "halo-bank-legacy-pins-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("pins.db");
        let json_path = dir.join("pins.json");
        let sp = "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-my-app-1.0";
        std::fs::write(
            &json_path,
            serde_json::json!({
                "my-app-x86_64-linux": {
                    "storePath": sp,
                    "source": "ci",
                    "updated": "2026-12-17T00:00:00Z"
                }
            })
            .to_string(),
        )
        .unwrap();
        let conn = init_pins_db(&db_path, Some(&json_path)).unwrap();
        drop(conn);

        let stored_pins: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let stored_put = stored_pins.clone();
        let stored_get = stored_pins.clone();
        let app = axum::Router::new()
            .route(
                "/readyz",
                get(|| async { Json(serde_json::json!({ "status": "ok" })) }),
            )
            .route(
                "/api/v1/caches",
                get(|| async {
                    Json(serde_json::json!({
                        "caches": [{
                            "name": "packages",
                            "is_public": true,
                            "object_count": 1,
                            "pin_count": 0
                        }]
                    }))
                }),
            )
            .route(
                "/api/v1/caches/packages/pins",
                get(move || {
                    let s = stored_get.clone();
                    async move {
                        let items: Vec<_> = s
                            .lock()
                            .unwrap()
                            .iter()
                            .map(|(n, p)| {
                                serde_json::json!({
                                    "name": n,
                                    "store_path": p,
                                    "updated_at": "2026-12-18T00:00:00Z",
                                    "broken": false
                                })
                            })
                            .collect();
                        Json(serde_json::json!({ "items": items, "total": items.len() }))
                    }
                }),
            )
            .route(
                "/packages/-/pins/{name}",
                put(move |AxumPath(name): AxumPath<String>, body: Bytes| {
                    let s = stored_put.clone();
                    async move {
                        let val: serde_json::Value =
                            serde_json::from_slice(&body).unwrap_or_default();
                        let sp = val["storePath"].as_str().unwrap_or("").to_owned();
                        s.lock().unwrap().push((name, sp));
                        StatusCode::OK
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let backend = BankBackend::new(
            reqwest::Client::new(),
            format!("http://{addr}"),
            None,
            TokenFileLoader::new(None),
            None,
            "bank".to_owned(),
            None,
            Some(db_path),
            Some(json_path),
            None,
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(60), 64),
        );

        let ov = backend.overview().await.unwrap();
        assert_eq!(ov.pins.len(), 1);
        assert_eq!(ov.pins[0].name, "my-app-x86_64-linux");
        assert_eq!(ov.pins[0].store_path, sp);
        assert_eq!(ov.caches[0].pin_count, 1);
        assert_eq!(stored_pins.lock().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

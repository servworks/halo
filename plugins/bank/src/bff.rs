//! BFF plugin & pooled HTTP client with Host header, SQLite pins migration, closures, tokens, and GC for `bank`.

use crate::bff_ext::{
    discover_release_repos_sqlite, encode_path_segments, filter_public_caches_in_analytics,
    is_valid_hex64, is_valid_nix_hash, parse_artifact_value, parse_prometheus_metrics,
    populate_cache_asset_counts, read_artifacts_sqlite, read_cache_config_sqlite,
    read_lfs_cache_listing, read_oci_cache_listing, read_oci_repos_overview,
    read_release_refs_sqlite, read_release_repo_sqlite, read_storage_analytics,
    read_store_path_detail, resolve_oci_digest_sqlite, search_paths_across_caches,
    validate_oci_ref, validate_oci_repo_slug, validate_rel_path,
};
use crate::protocol::{
    ArtifactEntry, BankMetricsSnapshot, BankOverview, BankSshKeyItem, BulkDeletePathsReq,
    BulkDeletePinsReq, CacheConfigInfo, CacheRetentionConfig, CacheStorageOverview, CacheSummary,
    CreateBankSshKeyReq, CreateBankTokenReq, CreateCacheReq, CreatedBankToken, GlobalPathHit,
    IssuedToken, LfsCacheListing, LfsOverview, OciCacheListing, OciManifestInspect,
    OciReferrerItem, PathListResult, PathRetentionState, PinEntry, PinTokenStatus,
    PrunePreviewResult, PruneReq, PruneSamplePath, PutPinReq, PutReleaseRefReq, ReleaseAsset,
    ReleaseChannelRef, ReleaseRepoView, RevokeJtiReq, SYSTEMS, StorageAnalytics, StorePathDetail,
    StorePathItem, UpdateCacheReq,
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
    send_text_with_token, unix_now,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem, UiError,
    routes::encode_segment,
};
use reqwest::Method;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;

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
        cfg.server_db = env_path("BANK_DB_PATH")
            .or_else(|| env_path("ATTICD_DB_PATH"))
            .or_else(|| env_path("CACHE_DB"))
            .or_else(|| {
                let atticd = PathBuf::from("/var/lib/atticd/server.db");
                if atticd.is_file() {
                    return Some(atticd);
                }
                let bank = PathBuf::from("/var/lib/bank/server.db");
                if bank.is_file() { Some(bank) } else { None }
            });
        cfg.ui_db = env_path("BANK_UI_DB")
            .or_else(|| env_path("CACHE_UI_DB"))
            .or_else(|| {
                let atticd = PathBuf::from("/var/lib/atticd/ui.db");
                if atticd.is_file() { Some(atticd) } else { None }
            });
        if let Some(v) = env_str("BANK_BIN") {
            cfg.admin_bin = v;
        }
        cfg.gc_cmd = env_str("CACHE_GC").or_else(|| env_str("BANK_GC_CMD"));
        cfg.server_config = env_path("BANK_CONFIG");
        cfg.pins_db = env_path("BANK_PINS_DB");
        cfg.legacy_pins_json = env_path("BANK_PINS_JSON")
            .or_else(|| env_path("CACHE_PINS_FILE"))
            .or_else(|| env_path("BANK_LEGACY_PINS_JSON"))
            .or_else(|| {
                let atticd = PathBuf::from("/var/lib/atticd/pins.json");
                if atticd.is_file() { Some(atticd) } else { None }
            });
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
            .route("/bff/v1/bank/caches", post(bank_create_cache))
            .route(
                "/bff/v1/bank/caches/{cache}",
                patch(bank_update_cache).delete(bank_delete_cache),
            )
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
            .route("/bff/v1/bank/caches/{cache}/oci", get(bank_list_oci))
            .route(
                "/bff/v1/bank/caches/{cache}/oci/manifest",
                get(bank_inspect_oci_manifest).delete(bank_delete_oci_manifest),
            )
            .route(
                "/bff/v1/bank/caches/{cache}/artifacts",
                get(bank_list_cache_artifacts).delete(bank_delete_cache_artifact),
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
                put(bank_put_release_ref),
            )
            .route("/bff/v1/bank/caches/{cache}/lfs", get(bank_list_lfs))
            .route(
                "/bff/v1/bank/caches/{cache}/lfs/download",
                get(bank_download_lfs),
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
            .route("/bff/v1/bank/pin-token", get(bank_get_pin_token))
            .route("/bff/v1/bank/pin-token/reveal", post(bank_reveal_pin_token))
            .route("/bff/v1/bank/clean", post(bank_clean))
            .route("/bff/v1/bank/clean/preview", post(bank_clean_preview))
            .route("/bff/v1/bank/gc", post(bank_trigger_gc))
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
struct SearchQuery {
    q: String,
}

async fn bank_search_paths(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> BffResult<Json<Vec<GlobalPathHit>>> {
    let is_admin = state.host.identity(&headers).is_admin_for("bank");
    Ok(Json(state.backend.search_paths(&q.q, is_admin)))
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
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.get_path_detail(&cache, &q.path).await?))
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
    Ok(Json(state.backend.list_oci(&cache)))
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

async fn bank_list_lfs(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<LfsCacheListing>> {
    let _ = require_cache_read(&state, &headers, &cache).await?;
    Ok(Json(state.backend.list_cache_lfs(&cache)))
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
    match state.backend.export_cachix_pins() {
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
    match state.backend.has_store_path(&store_path) {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::CONFLICT,
                "path is not in the cache; push it first\n",
            )
                .into_response();
        }
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}\n")).into_response();
        }
    }
    if let Err(e) = state
        .backend
        .write_pin_record(&name, &store_path, "ci-token")
        .await
    {
        return (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}\n")).into_response();
    }
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{name} -> {store_path}\n"),
    )
        .into_response()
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
    server_db: Option<PathBuf>,
    ui_db: Option<PathBuf>,
    admin_bin: String,
    gc_cmd: Option<String>,
    server_config: Option<PathBuf>,
    pins_db: Option<Mutex<Connection>>,
    pins_json: Option<PathBuf>,
    pins_lock: Mutex<()>,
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
        server_db: Option<PathBuf>,
        admin_bin: String,
        server_config: Option<PathBuf>,
        pins_db_path: Option<PathBuf>,
        legacy_pins_json: Option<PathBuf>,
        pin_token_env: Option<String>,
        pin_token_file: TokenFileLoader,
        cache: BffCache,
    ) -> Self {
        let pins_db = pins_db_path
            .and_then(|p| init_pins_db(&p, legacy_pins_json.as_deref()).ok())
            .map(Mutex::new);
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            host_header,
            token,
            server_db,
            ui_db: None,
            admin_bin,
            gc_cmd: None,
            server_config,
            pins_db,
            pins_json: legacy_pins_json,
            pins_lock: Mutex::new(()),
            pin_token_env,
            pin_token_file,
            gc_running: AtomicBool::new(false),
            gc_last: Mutex::new("not run since startup".to_owned()),
            cache,
        }
    }

    pub fn with_ui_db(mut self, ui_db: Option<PathBuf>) -> Self {
        self.ui_db = ui_db;
        self
    }

    pub fn with_gc_cmd(mut self, gc_cmd: Option<String>) -> Self {
        self.gc_cmd = gc_cmd;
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

    pub fn has_store_path(&self, store_path: &str) -> anyhow::Result<bool> {
        self.has_store_path_in_cache(store_path, None)
    }

    pub fn has_store_path_in_cache(
        &self,
        store_path: &str,
        cache_name: Option<&str>,
    ) -> anyhow::Result<bool> {
        let Some(db_path) = &self.server_db else {
            return Ok(false);
        };
        if !db_path.is_file() {
            return Ok(false);
        }
        let conn = open_readonly_sqlite(db_path)?;
        if let Some(cache) = cache_name {
            let mut stmt = conn.prepare(
                "SELECT 1 FROM object o JOIN cache c ON c.id = o.cache_id
                 WHERE c.deleted_at IS NULL AND c.name = ?1 AND o.store_path = ?2 LIMIT 1",
            )?;
            Ok(stmt.exists(params![cache, store_path])?)
        } else {
            let mut stmt = conn.prepare(
                "SELECT 1 FROM object o JOIN cache c ON c.id = o.cache_id
                 WHERE c.deleted_at IS NULL AND o.store_path = ?1 LIMIT 1",
            )?;
            Ok(stmt.exists(params![store_path])?)
        }
    }

    pub fn export_cachix_pins(&self) -> anyhow::Result<Vec<CachixPin>> {
        let pins = read_pins_json(self.pins_json.as_deref());
        let held = read_caches_by_path(self.server_db.as_deref(), false)?;
        let mut out = Vec::new();
        for (name, rec) in pins {
            if rec.store_path.is_empty() {
                continue;
            }
            let caches: Vec<String> = held
                .get(&rec.store_path)
                .map(|s| s.iter().cloned().collect())
                .unwrap_or_default();
            if caches.is_empty() {
                continue;
            }
            out.push(CachixPin {
                name,
                last_revision: CachixPinRevision {
                    store_path: rec.store_path,
                },
                caches,
            });
        }
        Ok(out)
    }

    pub async fn write_pin_record(
        &self,
        name: &str,
        store_path: &str,
        actor: &str,
    ) -> anyhow::Result<()> {
        let now = utc_now_rfc3339();
        if let Some(pins_path) = &self.pins_json {
            let _guard = self.pins_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut pins = read_pins_json(Some(pins_path));
            pins.insert(
                name.to_owned(),
                RawPinRecord {
                    store_path: store_path.to_owned(),
                    updated: now.clone(),
                    source: "api".to_owned(),
                    cache_hint: None,
                    updated_by: Some(actor.to_owned()),
                },
            );
            write_pins_json_atomic(pins_path, &pins)?;
        }
        if let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
        {
            let cache_name = read_caches_by_path(self.server_db.as_deref(), true)
                .ok()
                .and_then(|m| m.get(store_path).and_then(|s| s.iter().next().cloned()))
                .unwrap_or_else(|| "packages".to_owned());
            let _ = conn.execute(
                "INSERT INTO pins(cache, name, store_path, source, updated_at, updated_by)
                 VALUES (?1, ?2, ?3, 'api', ?4, ?5)
                 ON CONFLICT(cache, name) DO UPDATE SET
                   store_path = excluded.store_path,
                   updated_at = excluded.updated_at,
                   updated_by = excluded.updated_by",
                params![cache_name, name, store_path, now, actor],
            );
        }
        self.cache.invalidate("bank:overview").await;
        Ok(())
    }

    fn extra_headers(&self) -> Vec<(&str, &str)> {
        match &self.host_header {
            Some(h) => vec![("host", h.as_str())],
            None => Vec::new(),
        }
    }

    /// Collects pins from pins.json, local SQLite pins_db, and upstream API.
    async fn load_raw_pins(&self, cache_names: &[String]) -> BTreeMap<String, RawPinRecord> {
        let mut pins = read_pins_json(self.pins_json.as_deref());

        if let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
            && let Ok(mut stmt) = conn.prepare(
                "SELECT cache, name, store_path, source, updated_at, updated_by FROM pins ORDER BY name",
            )
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    RawPinRecord {
                        store_path: row.get::<_, String>(2)?,
                        source: row.get::<_, String>(3).unwrap_or_else(|_| "api".to_owned()),
                        updated: row.get::<_, String>(4).unwrap_or_default(),
                        cache_hint: row.get::<_, String>(0).ok().filter(|s| !s.is_empty()),
                        updated_by: row.get::<_, Option<String>>(5).ok().flatten(),
                    },
                ))
            })
        {
            for (name, rec) in rows.flatten() {
                if !rec.store_path.is_empty() {
                    pins.entry(name).or_insert(rec);
                }
            }
        }

        if pins.is_empty() {
            let hdrs = self.extra_headers();
            let targets: Vec<String> = if cache_names.is_empty() {
                vec!["packages".to_owned()]
            } else {
                cache_names.to_vec()
            };
            for cache in targets {
                let url = format!("{}/{}/-/pins", self.base_url, encode_segment(&cache));
                if let Ok(map) = send_json_with_token::<BTreeMap<String, serde_json::Value>>(
                    &self.http,
                    &self.token,
                    Method::GET,
                    &url,
                    None,
                    &hdrs,
                )
                .await
                {
                    for (name, rec) in map {
                        let sp = rec
                            .get("storePath")
                            .or_else(|| rec.get("store_path"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned();
                        if sp.is_empty() {
                            continue;
                        }
                        pins.entry(name).or_insert(RawPinRecord {
                            store_path: sp,
                            updated: rec
                                .get("updatedAt")
                                .or_else(|| rec.get("updated_at"))
                                .or_else(|| rec.get("updated"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_owned(),
                            source: rec
                                .get("source")
                                .and_then(|v| v.as_str())
                                .unwrap_or("api")
                                .to_owned(),
                            cache_hint: Some(cache.clone()),
                            updated_by: rec
                                .get("updatedBy")
                                .or_else(|| rec.get("updated_by"))
                                .and_then(|v| v.as_str())
                                .map(str::to_owned),
                        });
                    }
                }
            }
        }

        pins
    }

    pub async fn overview(&self) -> BffResult<BankOverview> {
        const KEY: &str = "bank:overview";
        if let Some(ov) = self.cache.get_json::<BankOverview>(KEY).await {
            return Ok(ov);
        }
        let hdrs = self.extra_headers();
        let readyz = fetch_readyz(&self.http, &self.base_url, "bank").await;

        let (mut caches, mut storage, lfs) = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            read_bank_caches_and_storage(db_path).unwrap_or_else(|_| {
                (
                    Vec::new(),
                    CacheStorageOverview::default(),
                    LfsOverview::default(),
                )
            })
        } else {
            (
                Vec::new(),
                CacheStorageOverview::default(),
                LfsOverview::default(),
            )
        };

        let cache_names: Vec<String> = caches.iter().map(|c| c.name.clone()).collect();
        let raw_pins = self.load_raw_pins(&cache_names).await;

        let pins = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            populate_cache_asset_counts(db_path, &mut caches);
            enrich_caches_and_pins_from_sqlite(db_path, &mut caches, &raw_pins)
                .unwrap_or_else(|_| fallback_pins_from_raw(&raw_pins))
        } else {
            fallback_pins_from_raw(&raw_pins)
        };

        storage.gc_running = self.gc_running.load(Ordering::Relaxed);
        storage.gc_last = self
            .gc_last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        storage.pin_token_set = !self.pin_token().is_empty();
        if storage.free_disk_bytes == 0
            && let Some(db_path) = &self.server_db
        {
            storage.free_disk_bytes = free_disk_bytes_for(db_path);
        }

        let cache_names_for_art: Vec<String> =
            caches.iter().take(8).map(|c| c.name.clone()).collect();
        let art_batches: Vec<Vec<_>> = stream::iter(cache_names_for_art)
            .map(|cname| {
                let hdrs = hdrs.clone();
                let db_opt = self.server_db.clone();
                async move {
                    let url = format!("{}/{}/artifacts", self.base_url, encode_segment(&cname));
                    if let Ok(val) = send_json_with_token::<serde_json::Value>(
                        &self.http,
                        &self.token,
                        Method::GET,
                        &url,
                        None,
                        &hdrs,
                    )
                    .await
                        && let Some(arr) = val
                            .get("artifacts")
                            .and_then(|v| v.as_array())
                            .or_else(|| val.as_array())
                    {
                        arr.iter()
                            .map(|a| parse_artifact_value(&cname, a))
                            .collect()
                    } else if let Some(db_path) = &db_opt
                        && db_path.is_file()
                    {
                        read_artifacts_sqlite(db_path, &cname, None, None, None, None, 100, 0)
                    } else {
                        Vec::new()
                    }
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;
        let artifacts: Vec<_> = art_batches.into_iter().flatten().collect();

        let oci_repos = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            read_oci_repos_overview(db_path)
        } else {
            Vec::new()
        };

        let analytics = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            read_storage_analytics(db_path)
        } else {
            StorageAnalytics::default()
        };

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

    pub fn search_paths(&self, query: &str, include_private: bool) -> Vec<GlobalPathHit> {
        let Some(db_path) = &self.server_db else {
            return Vec::new();
        };
        if !db_path.is_file() {
            return Vec::new();
        }
        search_paths_across_caches(db_path, query, include_private, 50)
    }

    pub async fn get_path_detail(
        &self,
        cache: &str,
        store_path: &str,
    ) -> BffResult<StorePathDetail> {
        if !validate_cache_name(cache) || !validate_store_path(store_path) {
            return Err(BffError::bad_request("invalid cache or store path"));
        }
        let Some(db_path) = &self.server_db else {
            return Err(BffError::internal("bank database is not configured"));
        };
        if !db_path.is_file() {
            return Err(BffError::internal("bank database is not available"));
        }
        let raw_pins = self.load_raw_pins(&[cache.to_owned()]).await;
        let held_by_pins = read_bank_paths_with_pins(db_path, cache, &raw_pins)
            .ok()
            .and_then(|items| items.into_iter().find(|i| i.store_path == store_path))
            .map(|i| i.held_by_pins)
            .unwrap_or_default();
        let mut detail = read_store_path_detail(db_path, cache, store_path, held_by_pins)
            .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?
            .ok_or_else(|| BffError::not_found("store path not found"))?;
        if is_valid_nix_hash(&detail.hash) {
            let hdrs = self.extra_headers();
            let url = format!(
                "{}/{}/{}.narinfo",
                self.base_url,
                encode_segment(cache),
                detail.hash
            );
            if let Ok(raw) =
                send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs).await
            {
                detail.raw_narinfo = Some(raw);
            }
        }
        Ok(detail)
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
        let Some(db_path) = &self.server_db else {
            return Err(BffError::internal("bank database is not configured"));
        };
        if !db_path.is_file() {
            return Err(BffError::internal("bank database is not available"));
        }
        let raw_pins = self.load_raw_pins(&[cache.to_owned()]).await;
        let items = read_bank_paths_with_pins(db_path, cache, &raw_pins)
            .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?;
        let state_by_path: HashMap<String, Option<PathRetentionState>> =
            items.into_iter().map(|i| (i.store_path, i.state)).collect();

        let mut deletable = Vec::new();
        let mut skipped = 0usize;
        for sp in paths {
            if !validate_store_path(sp) {
                continue;
            }
            match state_by_path.get(sp).copied().flatten() {
                Some(PathRetentionState::Pinned | PathRetentionState::Needed) => skipped += 1,
                Some(_) => deletable.push(sp.as_str()),
                None => {}
            }
        }

        let mut deleted = 0usize;
        if !deletable.is_empty() {
            let conn = open_readwrite_sqlite(db_path)
                .map_err(|e| BffError::internal(format!("bank sqlite open failed: {e}")))?;
            for sp in deletable {
                let n = conn
                    .execute(
                        "DELETE FROM object
                         WHERE store_path = ?1
                           AND cache_id = (SELECT id FROM cache WHERE name = ?2 AND deleted_at IS NULL)",
                        params![sp, cache],
                    )
                    .map_err(|e| BffError::internal(format!("bulk delete failed: {e}")))?;
                deleted += n;
            }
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
        let raw_pins = self.load_raw_pins(&[cache.to_owned()]).await;
        let raw_items = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            read_bank_paths_with_pins(db_path, cache, &raw_pins)
                .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?
        } else {
            Vec::new()
        };

        let mut counts = BTreeMap::from([
            ("all".to_owned(), raw_items.len()),
            ("pinned".to_owned(), 0usize),
            ("needed".to_owned(), 0usize),
            ("kept".to_owned(), 0usize),
            ("unpinned".to_owned(), 0usize),
            ("new".to_owned(), 0usize),
        ]);
        let mut systems_set = BTreeSet::new();
        for item in &raw_items {
            if !item.system.is_empty() {
                systems_set.insert(item.system.clone());
            }
            let st_key = item
                .state
                .map(retention_state_key)
                .unwrap_or("kept")
                .to_owned();
            *counts.entry(st_key).or_insert(0usize) += 1;
        }

        let q = query.unwrap_or("").trim().to_ascii_lowercase();
        let sys_filter = system_filter.unwrap_or("").trim();
        let mut items: Vec<StorePathItem> = raw_items
            .into_iter()
            .filter(|item| {
                let matches_q = q.is_empty()
                    || item.store_path.to_ascii_lowercase().contains(&q)
                    || item.name.to_ascii_lowercase().contains(&q)
                    || item.hash.to_ascii_lowercase().contains(&q)
                    || item
                        .held_by_pins
                        .iter()
                        .any(|h| h.to_ascii_lowercase().contains(&q));
                let matches_state = state_filter.is_none_or(|sf| {
                    sf.is_empty()
                        || sf.eq_ignore_ascii_case("all")
                        || item
                            .state
                            .map(retention_state_key)
                            .unwrap_or("kept")
                            .eq_ignore_ascii_case(sf)
                });
                let matches_sys = sys_filter.is_empty() || item.system == sys_filter;
                matches_q && matches_state && matches_sys
            })
            .collect();

        let total = items.len();
        let per_page = 100usize;
        let total_pages = total.div_ceil(per_page).max(1);
        let page = page.clamp(1, total_pages);
        let start = (page - 1) * per_page;
        let page_items = if start < items.len() {
            items
                .drain(start..(start + per_page).min(items.len()))
                .collect()
        } else {
            Vec::new()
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
        if !validate_store_path(store_path) {
            return Err(BffError::bad_request("not a store path"));
        }
        let Some(db_path) = &self.server_db else {
            return Err(BffError::internal("bank database is not configured"));
        };
        if !db_path.is_file() {
            return Err(BffError::internal("bank database is not available"));
        }

        let raw_pins = self.load_raw_pins(&[cache.to_owned()]).await;
        let items = read_bank_paths_with_pins(db_path, cache, &raw_pins)
            .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?;
        let Some(target) = items.into_iter().find(|i| i.store_path == store_path) else {
            return Err(BffError::not_found("store path not found"));
        };
        match target.state {
            Some(PathRetentionState::Pinned) => {
                return Err(BffError(UiError::new(
                    409,
                    "conflict",
                    "that path is pinned; unpin it first",
                )));
            }
            Some(PathRetentionState::Needed) => {
                return Err(BffError(UiError::new(
                    409,
                    "conflict",
                    "a pinned path depends on it; unpin that first",
                )));
            }
            _ => {}
        }

        let conn = open_readwrite_sqlite(db_path)
            .map_err(|e| BffError::internal(format!("bank sqlite open failed: {e}")))?;
        conn.execute(
            "DELETE FROM object
             WHERE store_path = ?1
               AND cache_id = (SELECT id FROM cache WHERE name = ?2 AND deleted_at IS NULL)",
            params![store_path, cache],
        )
        .map_err(|e| BffError::internal(format!("delete store path failed: {e}")))?;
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
        if let Some(db_path) = &self.server_db
            && db_path.is_file()
            && let Ok(conn) = open_readonly_sqlite(db_path)
            && let Ok(mut stmt) = conn.prepare("SELECT 1 FROM cache WHERE name = ?1 LIMIT 1")
            && stmt.exists(params![req.name]).unwrap_or(false)
        {
            return Err(BffError(UiError::new(
                409,
                "conflict",
                format!("{} already exists", req.name),
            )));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/_api/v1/cache-config/{}",
            self.base_url,
            encode_segment(&req.name)
        );
        let body = serde_json::json!({
            "keypair": "Generate",
            "is_public": req.is_public,
            "store_dir": "/nix/store",
            "priority": 41,
            "upstream_cache_key_names": ["cache.nixos.org-1"],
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
        match send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await
        {
            Ok(val) => {
                let retention_period = val.get("retention_period").and_then(|v| {
                    if v.as_str() == Some("Global") {
                        Some(CacheRetentionConfig::Global)
                    } else {
                        v.get("Period").and_then(|p| p.as_u64()).map(|secs| {
                            CacheRetentionConfig::Period(secs.min(u32::MAX as u64) as u32)
                        })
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
                })
            }
            Err(err) => {
                if let Some(db_path) = &self.server_db
                    && db_path.is_file()
                    && let Some(cfg) = read_cache_config_sqlite(db_path, cache)
                {
                    return Ok(cfg);
                }
                Err(err)
            }
        }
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

    pub fn list_oci(&self, cache: &str) -> OciCacheListing {
        let Some(db_path) = &self.server_db else {
            return OciCacheListing::default();
        };
        if !db_path.is_file() {
            return OciCacheListing::default();
        }
        read_oci_cache_listing(db_path, cache)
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
        let url = format!(
            "{}/v2/{}/{}/manifests/{}",
            self.base_url,
            encode_segment(cache),
            encode_path_segments(repo),
            encode_segment(reference)
        );
        let accept = "application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.v2+json, application/vnd.docker.distribution.manifest.list.v2+json, application/json";
        let mut resp_opt = None;
        for attempt in 0..2 {
            let mut req = self.http.get(&url).header(header::ACCEPT, accept);
            if let Some(tok) = self.token.get() {
                req = req.bearer_auth(tok);
            }
            if let Some(ref h) = self.host_header {
                req = req.header("host", h.as_str());
            }
            let resp = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("OCI manifest fetch failed: {e}")))?;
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
        let hdr_digest = resp
            .headers()
            .get("docker-content-digest")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let media_type = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/vnd.oci.image.manifest.v1+json")
            .to_owned();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(BffError::from_upstream_response(status, &text));
        }
        let manifest_json: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "raw": text }));
        let digest = hdr_digest
            .or_else(|| {
                self.server_db
                    .as_deref()
                    .filter(|p| p.is_file())
                    .and_then(|db| resolve_oci_digest_sqlite(db, cache, repo, reference))
            })
            .unwrap_or_else(|| reference.to_owned());

        let mut referrers = Vec::new();
        if digest.starts_with("sha256:") {
            let ref_url = format!(
                "{}/v2/{}/{}/referrers/{}",
                self.base_url,
                encode_segment(cache),
                encode_path_segments(repo),
                encode_segment(&digest)
            );
            let hdrs = self.extra_headers();
            if let Ok(val) = send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &ref_url,
                None,
                &hdrs,
            )
            .await
                && let Some(arr) = val.get("manifests").and_then(|v| v.as_array())
            {
                for item in arr {
                    let annotations = item
                        .get("annotations")
                        .and_then(|v| v.as_object())
                        .map(|obj| {
                            obj.iter()
                                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                                .collect()
                        })
                        .unwrap_or_default();
                    referrers.push(OciReferrerItem {
                        digest: item
                            .get("digest")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        media_type: item
                            .get("mediaType")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        artifact_type: item
                            .get("artifactType")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned),
                        size_bytes: item.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                        annotations,
                    });
                }
            }
        }

        Ok(OciManifestInspect {
            repo: repo.to_owned(),
            reference: reference.to_owned(),
            digest,
            media_type,
            manifest_json,
            referrers,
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
        match send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &hdrs,
        )
        .await
        {
            Ok(val) => {
                let arr = val
                    .get("artifacts")
                    .and_then(|v| v.as_array())
                    .or_else(|| val.as_array())
                    .cloned()
                    .unwrap_or_default();
                Ok(arr.iter().map(|a| parse_artifact_value(cache, a)).collect())
            }
            Err(err) => {
                if let Some(db_path) = &self.server_db
                    && db_path.is_file()
                {
                    return Ok(read_artifacts_sqlite(
                        db_path, cache, prefix, kind, repo, platform, limit, offset,
                    ));
                }
                Err(err)
            }
        }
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
        let repos = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            discover_release_repos_sqlite(db_path, cache)
        } else {
            Vec::new()
        };
        let hdrs = self.extra_headers();
        let mut views = Vec::new();
        for repo in repos {
            let url = format!(
                "{}/{}/releases/{}",
                self.base_url,
                encode_segment(cache),
                encode_path_segments(&repo)
            );
            let sqlite_refs = self
                .server_db
                .as_deref()
                .filter(|p| p.is_file())
                .map(|db| read_release_refs_sqlite(db, cache, &repo))
                .unwrap_or_default();
            let ref_meta: HashMap<String, ReleaseChannelRef> = sqlite_refs
                .iter()
                .map(|r| (r.channel.clone(), r.clone()))
                .collect();

            if let Ok(val) = send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &url,
                None,
                &hdrs,
            )
            .await
            {
                let mut refs = Vec::new();
                if let Some(obj) = val.get("refs").and_then(|v| v.as_object()) {
                    for (ch, tgt) in obj {
                        let target = tgt.as_str().unwrap_or("").to_owned();
                        let meta = ref_meta.get(ch);
                        refs.push(ReleaseChannelRef {
                            channel: ch.clone(),
                            target,
                            updated_by: meta.and_then(|m| m.updated_by.clone()),
                            updated_at: meta.map(|m| m.updated_at.clone()).unwrap_or_default(),
                        });
                    }
                }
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
                                });
                            }
                        }
                        releases.insert(tag.clone(), assets);
                    }
                }
                views.push(ReleaseRepoView {
                    repo,
                    refs,
                    releases,
                });
            } else if let Some(db_path) = &self.server_db
                && db_path.is_file()
            {
                views.push(read_release_repo_sqlite(db_path, cache, &repo));
            }
        }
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

    pub fn list_cache_lfs(&self, cache: &str) -> LfsCacheListing {
        let Some(db_path) = &self.server_db else {
            return LfsCacheListing::default();
        };
        if !db_path.is_file() {
            return LfsCacheListing::default();
        }
        read_lfs_cache_listing(db_path, cache)
    }

    pub async fn delete_cache(&self, cache: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            let raw_pins = self.load_raw_pins(&[cache.to_owned()]).await;
            let pin_paths: HashSet<&str> =
                raw_pins.values().map(|p| p.store_path.as_str()).collect();
            if !pin_paths.is_empty()
                && let Ok(conn) = open_readonly_sqlite(db_path)
                && let Ok(mut stmt) = conn.prepare(
                    "SELECT o.store_path FROM object o JOIN cache c ON c.id = o.cache_id
                     WHERE c.name = ?1 AND c.deleted_at IS NULL",
                )
                && let Ok(rows) = stmt.query_map(params![cache], |r| r.get::<_, String>(0))
                && rows.flatten().any(|sp| pin_paths.contains(sp.as_str()))
            {
                return Err(BffError(UiError::new(
                    409,
                    "conflict",
                    "this cache still holds pinned paths; unpin them first",
                )));
            }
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

    pub async fn put_pin(&self, req: &PutPinReq, actor: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(&req.cache)
            || !validate_pin_name(&req.name)
            || !validate_store_path(&req.store_path)
        {
            return Err(BffError::bad_request("bad pin name or store path"));
        }
        if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            let exists = self
                .has_store_path_in_cache(&req.store_path, Some(&req.cache))
                .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?;
            if !exists {
                return Err(BffError(UiError::new(
                    409,
                    "conflict",
                    "that path is not in this cache",
                )));
            }
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/{}/-/pins/{}",
            self.base_url,
            encode_segment(&req.cache),
            encode_segment(&req.name)
        );
        let body = serde_json::json!({ "storePath": req.store_path });
        let upstream_res = send_text_with_token(
            &self.http,
            &self.token,
            Method::PUT,
            &url,
            Some(&body),
            &hdrs,
        )
        .await;
        if self.pins_json.is_none() && self.pins_db.is_none() {
            upstream_res?;
        }

        let now = utc_now_rfc3339();
        if let Some(pins_path) = &self.pins_json {
            let _guard = self.pins_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut pins = read_pins_json(Some(pins_path));
            pins.insert(
                req.name.clone(),
                RawPinRecord {
                    store_path: req.store_path.clone(),
                    updated: now.clone(),
                    source: "api".to_owned(),
                    cache_hint: Some(req.cache.clone()),
                    updated_by: Some(actor.to_owned()),
                },
            );
            write_pins_json_atomic(pins_path, &pins)
                .map_err(|e| BffError::internal(format!("failed to write pins file: {e}")))?;
        }
        if let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
        {
            let _ = conn.execute(
                "INSERT INTO pins(cache, name, store_path, source, updated_at, updated_by)
                 VALUES (?1, ?2, ?3, 'api', ?4, ?5)
                 ON CONFLICT(cache, name) DO UPDATE SET
                   store_path = excluded.store_path,
                   updated_at = excluded.updated_at,
                   updated_by = excluded.updated_by",
                params![req.cache, req.name, req.store_path, now, actor],
            );
        }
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
        if let Some(c) = cache
            && !validate_cache_name(c)
        {
            return Err(BffError::bad_request("invalid cache name"));
        }
        if let Some(c) = cache {
            let hdrs = self.extra_headers();
            let url = format!(
                "{}/{}/-/pins/{}",
                self.base_url,
                encode_segment(c),
                encode_segment(name)
            );
            let upstream_res =
                send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
                    .await;
            if self.pins_json.is_none() && self.pins_db.is_none() {
                upstream_res?;
            }
        }
        if let Some(pins_path) = &self.pins_json {
            let _guard = self.pins_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut pins = read_pins_json(Some(pins_path));
            if pins.remove(name).is_some() {
                write_pins_json_atomic(pins_path, &pins)
                    .map_err(|e| BffError::internal(format!("failed to write pins file: {e}")))?;
            }
        }
        if let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
        {
            if let Some(c) = cache {
                let _ = conn.execute(
                    "DELETE FROM pins WHERE cache = ?1 AND name = ?2",
                    params![c, name],
                );
            } else {
                let _ = conn.execute("DELETE FROM pins WHERE name = ?1", params![name]);
            }
        }
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("unpinned {name}"),
            redirect: None,
        })
    }

    async fn run_bank_admin(&self, args: &[&str]) -> BffResult<String> {
        let mut cmd = Command::new(&self.admin_bin);
        if let Some(cfg_path) = &self.server_config {
            cmd.arg("-f").arg(cfg_path);
        }
        cmd.arg("admin").args(args);
        let out = cmd
            .output()
            .await
            .map_err(|e| BffError::upstream(format!("failed to invoke bank admin: {e}")))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let msg = if stderr.trim().is_empty() {
                stdout.trim().to_owned()
            } else {
                stderr.trim().to_owned()
            };
            return Err(BffError::upstream(format!("bank admin failed: {msg}")));
        }
        Ok(stdout)
    }

    async fn run_gc_command(&self) -> BffResult<String> {
        if let Some(ref raw) = self.gc_cmd {
            let parts: Vec<&str> = raw.split_whitespace().collect();
            if let Some((bin, args)) = parts.split_first() {
                let out =
                    Command::new(bin).args(args).output().await.map_err(|e| {
                        BffError::upstream(format!("failed to invoke bank gc: {e}"))
                    })?;
                let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let msg = if stderr.trim().is_empty() {
                        stdout.trim().to_owned()
                    } else {
                        stderr.trim().to_owned()
                    };
                    return Err(BffError::upstream(format!("bank gc failed: {msg}")));
                }
                return Ok(stdout);
            }
        }
        self.run_bank_admin(&["gc"]).await
    }

    pub async fn list_tokens(&self, cache_filter: Option<&str>) -> BffResult<Vec<IssuedToken>> {
        let mut tokens = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            match read_bank_tokens(db_path) {
                Ok(list) => list,
                Err(_) => self.read_ui_db_tokens(),
            }
        } else if self.ui_db.as_ref().is_some_and(|p| p.is_file()) {
            self.read_ui_db_tokens()
        } else {
            let stdout = self.run_bank_admin(&["token", "list", "--json"]).await?;
            let arr: Vec<serde_json::Value> = serde_json::from_str(&stdout).unwrap_or_default();
            arr.into_iter()
                .map(|t| {
                    let raw_name = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let created_at = t
                        .get("created_at")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned();
                    let expires_at = t
                        .get("expires_at")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned);
                    let (cache, access, parsed_val, created_by) = parse_token_label(raw_name);
                    let validity = if !parsed_val.is_empty() {
                        parsed_val
                    } else {
                        derive_validity(&created_at, expires_at.as_deref())
                    };
                    IssuedToken {
                        id: t
                            .get("jti")
                            .or_else(|| t.get("id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        cache,
                        sub: t
                            .get("subject")
                            .or_else(|| t.get("sub"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        access,
                        validity,
                        created_at,
                        created_by,
                        expires_at,
                        revoked: t.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false),
                    }
                })
                .collect()
        };

        if let Some(ui_tokens) = self
            .ui_db
            .as_ref()
            .filter(|p| p.is_file())
            .map(|_| self.read_ui_db_tokens())
        {
            for tok in &mut tokens {
                if (tok.created_by.is_empty() || tok.validity.is_empty())
                    && let Some(matched) = ui_tokens
                        .iter()
                        .find(|u| u.sub == tok.sub && u.cache == tok.cache)
                {
                    if tok.created_by.is_empty() {
                        tok.created_by = matched.created_by.clone();
                    }
                    if tok.validity.is_empty() {
                        tok.validity = matched.validity.clone();
                    }
                }
            }
        }

        if let Some(c) = cache_filter.filter(|s| !s.is_empty()) {
            tokens.retain(|t| t.cache == c);
        }
        Ok(tokens)
    }

    fn read_ui_db_tokens(&self) -> Vec<IssuedToken> {
        let Some(path) = &self.ui_db else {
            return Vec::new();
        };
        let Ok(conn) = open_readonly_sqlite(path) else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT cache, sub, access, validity, created, by FROM tokens ORDER BY created DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok(IssuedToken {
                id: String::new(),
                cache: r.get::<_, String>(0).unwrap_or_else(|_| "*".to_owned()),
                sub: r.get::<_, String>(1).unwrap_or_default(),
                access: normalize_access_label(&r.get::<_, String>(2).unwrap_or_default()),
                validity: r.get::<_, String>(3).unwrap_or_default(),
                created_at: r.get::<_, String>(4).unwrap_or_default(),
                created_by: r.get::<_, String>(5).unwrap_or_default(),
                expires_at: None,
                revoked: false,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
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

        let mut args = vec![
            "token",
            "create",
            "--sub",
            req.sub.as_str(),
            "--name",
            label.as_str(),
            "--validity",
            req.validity.trim(),
            "--read",
            req.cache.as_str(),
            "--json",
        ];
        if is_push {
            args.push("--write");
            args.push(req.cache.as_str());
        }
        if is_delete {
            args.push("--delete");
            args.push(req.cache.as_str());
        }
        if is_admin_tok {
            args.push("--admin");
        }
        let alg_clean = req.alg.as_deref().map(str::trim).unwrap_or("");
        if !alg_clean.is_empty() {
            let normalized = match alg_clean.to_ascii_lowercase().as_str() {
                "hs512" => "hs512",
                "mldsa65" | "ml-dsa-65" => "mldsa65",
                _ => return Err(BffError::bad_request("unsupported signing algorithm")),
            };
            args.push("--alg");
            args.push(normalized);
        }
        let stdout = self.run_bank_admin(&args).await?;
        let val: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|e| BffError::upstream(format!("invalid bank admin JSON: {e}")))?;

        if let Some(ui_path) = &self.ui_db
            && let Ok(conn) = Connection::open(ui_path)
        {
            let _ = conn.busy_timeout(Duration::from_secs(10));
            let _ = conn.execute(
                "CREATE TABLE IF NOT EXISTS tokens (cache TEXT, sub TEXT, access TEXT, validity TEXT, created TEXT, by TEXT)",
                [],
            );
            let _ = conn.execute(
                "INSERT INTO tokens (cache, sub, access, validity, created, by) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![req.cache, req.sub, access_label, req.validity.trim(), utc_now_rfc3339(), actor],
            );
        }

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
        let _ = self
            .run_bank_admin(&["token", "revoke", id, "--json"])
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("token {id} revoked"),
            redirect: None,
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

    pub async fn preview_prune(&self, cache_name: Option<&str>) -> BffResult<PrunePreviewResult> {
        if let Some(c) = cache_name
            && !validate_cache_name(c)
        {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let Some(db_path) = &self.server_db else {
            return Ok(PrunePreviewResult {
                cache: cache_name.map(str::to_owned),
                ..PrunePreviewResult::default()
            });
        };
        if !db_path.is_file() {
            return Ok(PrunePreviewResult {
                cache: cache_name.map(str::to_owned),
                ..PrunePreviewResult::default()
            });
        }
        let targets: Vec<String> = match cache_name {
            Some(c) => vec![c.to_owned()],
            None => vec!["bresilla".to_owned(), "packages".to_owned()],
        };
        let raw_pins = self.load_raw_pins(&targets).await;
        if raw_pins.is_empty() {
            return Ok(PrunePreviewResult {
                cache: cache_name.map(str::to_owned),
                ..PrunePreviewResult::default()
            });
        }

        let cutoff_secs = unix_now() - 86_400;
        let mut count = 0usize;
        let mut reclaimable_bytes = 0u64;
        let mut samples: Vec<PruneSamplePath> = Vec::new();

        for target in targets {
            if !is_pruned_cache(&target) {
                continue;
            }
            let conn = open_readonly_sqlite(db_path)
                .map_err(|e| BffError::internal(format!("bank sqlite open failed: {e}")))?;
            let objects = read_cache_objects_by_name(&conn, &target)
                .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?;
            let (pinned_by, needed_by) = resolve_closure(&objects, &raw_pins);
            if pinned_by.is_empty() {
                continue;
            }
            for o in objects {
                if !pinned_by.contains_key(&o.store_path)
                    && !needed_by.contains_key(&o.store_path)
                    && parse_iso_to_epoch(&o.created_at).unwrap_or(0) < cutoff_secs
                {
                    count += 1;
                    reclaimable_bytes = reclaimable_bytes.saturating_add(o.nar_size);
                    samples.push(PruneSamplePath {
                        cache: target.clone(),
                        store_path: o.store_path,
                        nar_size_bytes: o.nar_size,
                        created_at: o.created_at,
                    });
                }
            }
        }
        samples.sort_by_key(|a| std::cmp::Reverse(a.nar_size_bytes));
        samples.truncate(25);
        Ok(PrunePreviewResult {
            cache: cache_name.map(str::to_owned),
            count,
            reclaimable_bytes,
            sample_paths: samples,
        })
    }

    pub async fn prune_unpinned(&self, cache_name: Option<&str>) -> BffResult<usize> {
        if let Some(c) = cache_name
            && !validate_cache_name(c)
        {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let Some(db_path) = &self.server_db else {
            return Ok(0);
        };
        if !db_path.is_file() {
            return Ok(0);
        }

        let targets: Vec<String> = match cache_name {
            Some(c) => vec![c.to_owned()],
            None => vec!["bresilla".to_owned(), "packages".to_owned()],
        };
        let raw_pins = self.load_raw_pins(&targets).await;
        if raw_pins.is_empty() {
            return Ok(0);
        }

        let cutoff_secs = unix_now() - 86_400;
        let mut deleted = 0usize;

        for target in targets {
            if !is_pruned_cache(&target) {
                continue;
            }
            let objects = {
                let conn = open_readonly_sqlite(db_path)
                    .map_err(|e| BffError::internal(format!("bank sqlite open failed: {e}")))?;
                read_cache_objects_by_name(&conn, &target)
                    .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?
            };
            let (pinned_by, needed_by) = resolve_closure(&objects, &raw_pins);
            if pinned_by.is_empty() {
                continue;
            }
            let doomed: Vec<i64> = objects
                .iter()
                .filter(|o| {
                    !pinned_by.contains_key(&o.store_path)
                        && !needed_by.contains_key(&o.store_path)
                        && parse_iso_to_epoch(&o.created_at).unwrap_or(0) < cutoff_secs
                })
                .map(|o| o.id)
                .collect();

            if !doomed.is_empty() {
                let conn = open_readwrite_sqlite(db_path)
                    .map_err(|e| BffError::internal(format!("bank sqlite open failed: {e}")))?;
                for id in &doomed {
                    conn.execute("DELETE FROM object WHERE id = ?1", params![id])
                        .map_err(|e| BffError::internal(format!("prune delete failed: {e}")))?;
                }
                deleted += doomed.len();
            }
        }

        self.cache.invalidate("bank:overview").await;
        Ok(deleted)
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

        let mut prev_left: Option<u64> = None;
        let mut last_msg = String::new();
        for pass in 1..=200u32 {
            if let Err(err) = self.run_gc_command().await {
                let msg = format!("failed: {}", err.0.message);
                *self.gc_last.lock().unwrap_or_else(|e| e.into_inner()) = msg;
                self.cache.invalidate("bank:overview").await;
                return Err(err);
            }
            let left = self.count_deleted_chunks();
            let stamp = utc_now_minute();
            last_msg = format!("pass {pass} at {stamp}: {left} deleted chunks left");
            *self.gc_last.lock().unwrap_or_else(|e| e.into_inner()) = last_msg.clone();
            if left == 0 || prev_left == Some(left) {
                break;
            }
            prev_left = Some(left);
        }
        self.cache.invalidate("bank:overview").await;
        Ok(last_msg)
    }

    fn count_deleted_chunks(&self) -> u64 {
        let Some(db_path) = &self.server_db else {
            return 0;
        };
        let Ok(conn) = open_readonly_sqlite(db_path) else {
            return 0;
        };
        conn.query_row("SELECT COUNT(*) FROM chunk WHERE state = 'D'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0)
        .max(0) as u64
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

fn open_readonly_sqlite(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(Duration::from_secs(15));
    Ok(conn)
}

fn open_readwrite_sqlite(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(Duration::from_secs(15));
    let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
    Ok(conn)
}

/// Initializes the local SQLite `pins` table and performs one-time migration from `pins.json`.
pub fn init_pins_db(db_path: &Path, legacy_json: Option<&Path>) -> anyhow::Result<Connection> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(db_path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS pins (
            cache TEXT NOT NULL,
            name TEXT NOT NULL,
            store_path TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT 'api',
            updated_at TEXT NOT NULL,
            updated_by TEXT,
            PRIMARY KEY (cache, name)
        );
        CREATE TABLE IF NOT EXISTS migrations (
            name TEXT PRIMARY KEY,
            applied_at TEXT NOT NULL
        );",
    )?;

    if let Some(legacy_path) = legacy_json
        && legacy_path.is_file()
    {
        let already: i64 = conn.query_row(
            "SELECT COUNT(*) FROM migrations WHERE name = 'import_pins_json'",
            [],
            |r| r.get(0),
        )?;
        if already == 0
            && let Ok(text) = std::fs::read_to_string(legacy_path)
            && let Ok(map) = serde_json::from_str::<BTreeMap<String, serde_json::Value>>(&text)
        {
            for (name, rec) in map {
                let sp = rec
                    .get("storePath")
                    .or_else(|| rec.get("store_path"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if sp.is_empty() {
                    continue;
                }
                let src = rec.get("source").and_then(|v| v.as_str()).unwrap_or("api");
                let updated = rec.get("updated").and_then(|v| v.as_str()).unwrap_or("");
                let _ = conn.execute(
                    "INSERT OR IGNORE INTO pins(cache, name, store_path, source, updated_at)
                     VALUES ('packages', ?1, ?2, ?3, ?4)",
                    params![name, sp, src, updated],
                );
            }
            let _ = conn.execute(
                "INSERT INTO migrations(name, applied_at) VALUES ('import_pins_json', datetime('now'))",
                [],
            );
        }
    }
    Ok(conn)
}

fn is_pruned_cache(name: &str) -> bool {
    matches!(name, "bresilla" | "packages")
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

fn store_path_base(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

fn parse_refs_json(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

fn free_disk_bytes_for(path: &Path) -> u64 {
    let dir = path
        .parent()
        .filter(|p| p.exists())
        .or_else(|| if path.exists() { Some(path) } else { None })
        .unwrap_or_else(|| Path::new("/"));
    let Ok(out) = std::process::Command::new("df")
        .args(["-k", "-P"])
        .arg(dir)
        .output()
    else {
        return 0;
    };
    if !out.status.success() {
        return 0;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(line) = text.lines().nth(1) else {
        return 0;
    };
    line.split_whitespace()
        .nth(3)
        .and_then(|s| s.parse::<u64>().ok())
        .map(|kb| kb.saturating_mul(1024))
        .unwrap_or(0)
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

fn parse_token_label(raw: &str) -> (String, String, String, String) {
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

#[derive(Debug, Clone)]
struct RawObjectRow {
    id: i64,
    store_path: String,
    references: Vec<String>,
    system: String,
    nar_size: u64,
    created_at: String,
}

fn read_cache_objects_by_name(conn: &Connection, cache: &str) -> anyhow::Result<Vec<RawObjectRow>> {
    let sql_with_refs = "SELECT o.id, o.store_path, COALESCE(o.\"references\", '[]'), COALESCE(o.system, ''), COALESCE(n.nar_size, 0), COALESCE(o.created_at, '')
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.name = ?1 AND c.deleted_at IS NULL
         ORDER BY o.created_at DESC";
    let sql_no_refs = "SELECT o.id, o.store_path, '[]', COALESCE(o.system, ''), COALESCE(n.nar_size, 0), COALESCE(o.created_at, '')
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.name = ?1 AND c.deleted_at IS NULL
         ORDER BY o.created_at DESC";
    let sql_minimal = "SELECT o.id, o.store_path, '[]', '', 0, ''
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         WHERE c.name = ?1 AND c.deleted_at IS NULL";
    let mut stmt = conn
        .prepare(sql_with_refs)
        .or_else(|_| conn.prepare(sql_no_refs))
        .or_else(|_| conn.prepare(sql_minimal))?;
    let rows = stmt.query_map(params![cache], |row| {
        let refs_raw: String = row.get(2).unwrap_or_default();
        Ok(RawObjectRow {
            id: row.get(0).unwrap_or(0),
            store_path: row.get(1)?,
            references: parse_refs_json(&refs_raw),
            system: row.get(3).unwrap_or_default(),
            nar_size: row.get::<_, i64>(4).unwrap_or(0).max(0) as u64,
            created_at: row.get(5).unwrap_or_default(),
        })
    })?;
    Ok(rows.flatten().collect())
}

fn infer_systems(
    conn: &Connection,
    pins: &BTreeMap<String, RawPinRecord>,
) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for (pin_name, rec) in pins {
        for sys in SYSTEMS {
            if pin_name.ends_with(&format!("-{sys}")) {
                found.insert(store_path_base(&rec.store_path).to_owned(), sys.to_owned());
            }
        }
    }
    if found.is_empty() {
        return found;
    }
    if let Ok(mut stmt) =
        conn.prepare("SELECT store_path, COALESCE(\"references\", '[]') FROM object")
        && let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1).unwrap_or_default(),
            ))
        })
    {
        for (sp, refs_raw) in rows.flatten() {
            if let Some(sys) = found.get(store_path_base(&sp)).cloned() {
                for r in parse_refs_json(&refs_raw) {
                    found
                        .entry(store_path_base(&r).to_owned())
                        .or_insert_with(|| sys.clone());
                }
            }
        }
    }
    found
}

fn resolve_closure(
    objects: &[RawObjectRow],
    pins: &BTreeMap<String, RawPinRecord>,
) -> (HashMap<String, Vec<String>>, HashMap<String, Vec<String>>) {
    let by_base: HashMap<&str, &RawObjectRow> = objects
        .iter()
        .map(|o| (store_path_base(&o.store_path), o))
        .collect();
    let mut pinned_by: HashMap<String, Vec<String>> = HashMap::new();
    let mut needed_by: HashMap<String, Vec<String>> = HashMap::new();

    for (pin_name, rec) in pins {
        let root_base = store_path_base(&rec.store_path);
        if !by_base.contains_key(root_base) {
            continue;
        }
        pinned_by
            .entry(rec.store_path.clone())
            .or_default()
            .push(pin_name.clone());

        let mut seen = HashSet::new();
        let mut queue = vec![root_base.to_owned()];
        while let Some(cur) = queue.pop() {
            if !seen.insert(cur.clone()) {
                continue;
            }
            let Some(obj) = by_base.get(cur.as_str()) else {
                continue;
            };
            if obj.store_path != rec.store_path {
                let holders = needed_by.entry(obj.store_path.clone()).or_default();
                if !holders.iter().any(|h| h == pin_name) {
                    holders.push(pin_name.clone());
                }
            }
            for r in &obj.references {
                queue.push(store_path_base(r).to_owned());
            }
        }
    }
    (pinned_by, needed_by)
}

fn enrich_caches_and_pins_from_sqlite(
    db_path: &Path,
    caches: &mut [CacheSummary],
    raw_pins: &BTreeMap<String, RawPinRecord>,
) -> anyhow::Result<Vec<PinEntry>> {
    let conn = open_readonly_sqlite(db_path)?;
    let cutoff_secs = unix_now() - 86_400;

    let mut caches_by_path: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut pushed_by_path: HashMap<String, String> = HashMap::new();
    let mut needed_by_cache: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();

    for c in caches.iter_mut() {
        let objects = read_cache_objects_by_name(&conn, &c.name).unwrap_or_default();
        let (pinned_by, needed_by) = resolve_closure(&objects, raw_pins);
        c.pin_count = pinned_by.values().map(|v| v.len() as u64).sum();
        if c.pruned {
            c.unpinned_count = objects
                .iter()
                .filter(|o| {
                    !pinned_by.contains_key(&o.store_path)
                        && !needed_by.contains_key(&o.store_path)
                        && parse_iso_to_epoch(&o.created_at).unwrap_or(0) < cutoff_secs
                })
                .count() as u64;
        } else {
            c.unpinned_count = 0;
        }
        for o in &objects {
            caches_by_path
                .entry(o.store_path.clone())
                .or_default()
                .insert(c.name.clone());
            if !o.created_at.is_empty() {
                pushed_by_path
                    .entry(o.store_path.clone())
                    .or_insert_with(|| o.created_at.clone());
            }
        }
        needed_by_cache.insert(c.name.clone(), needed_by);
    }

    let mut entries = Vec::new();
    for (name, rec) in raw_pins {
        if rec.store_path.is_empty() {
            continue;
        }
        let mut held_caches: Vec<String> = caches_by_path
            .get(&rec.store_path)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        if held_caches.is_empty()
            && let Some(hint) = &rec.cache_hint
        {
            held_caches.push(hint.clone());
        }
        let mut closure_count = 1u64;
        for cname in &held_caches {
            if let Some(needed_by) = needed_by_cache.get(cname) {
                let deps = needed_by
                    .values()
                    .filter(|holders| holders.iter().any(|h| h == name))
                    .count() as u64;
                closure_count = closure_count.max(1 + deps);
            }
        }
        let updated_at = if !rec.updated.is_empty() {
            rec.updated.clone()
        } else {
            pushed_by_path
                .get(&rec.store_path)
                .cloned()
                .unwrap_or_default()
        };
        entries.push(PinEntry {
            name: name.clone(),
            store_path: rec.store_path.clone(),
            cache: held_caches.first().cloned().unwrap_or_default(),
            caches: held_caches,
            source: if rec.source.is_empty() {
                "api".to_owned()
            } else {
                rec.source.clone()
            },
            updated_at,
            updated_by: rec.updated_by.clone(),
            closure_count,
        });
    }
    Ok(entries)
}

fn fallback_pins_from_raw(raw_pins: &BTreeMap<String, RawPinRecord>) -> Vec<PinEntry> {
    raw_pins
        .iter()
        .filter(|(_, rec)| !rec.store_path.is_empty())
        .map(|(name, rec)| {
            let caches: Vec<String> = rec.cache_hint.iter().cloned().collect();
            PinEntry {
                name: name.clone(),
                store_path: rec.store_path.clone(),
                cache: caches.first().cloned().unwrap_or_default(),
                caches,
                source: if rec.source.is_empty() {
                    "api".to_owned()
                } else {
                    rec.source.clone()
                },
                updated_at: rec.updated.clone(),
                updated_by: rec.updated_by.clone(),
                closure_count: 1,
            }
        })
        .collect()
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((s.len() * 3) / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for &b in s.as_bytes() {
        if b == b'=' {
            break;
        }
        if let Some(v) = b64_val(b) {
            buf = (buf << 6) | u32::from(v);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
        }
    }
    out
}

fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn extract_public_key(keypair: &str) -> String {
    let Some((name, rest)) = keypair.split_once(':') else {
        return keypair.to_owned();
    };
    let raw = b64_decode(rest.trim());
    if raw.len() <= 32 {
        return keypair.to_owned();
    }
    format!("{name}:{}", b64_encode(&raw[32..]))
}

/// Reads caches, chunk storage stats, and LFS counts directly from `bank`'s read-only SQLite DB.
pub fn read_bank_caches_and_storage(
    db_path: &Path,
) -> anyhow::Result<(Vec<CacheSummary>, CacheStorageOverview, LfsOverview)> {
    let conn = open_readonly_sqlite(db_path)?;
    let mut caches = Vec::new();
    let sql_with_key = "SELECT c.name, c.is_public, COUNT(o.id), COALESCE(SUM(n.nar_size), 0), MAX(o.created_at), COALESCE(c.keypair, '')
         FROM cache c
         LEFT JOIN object o ON o.cache_id = c.id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.deleted_at IS NULL
         GROUP BY c.id
         ORDER BY c.name";
    let sql_no_key = "SELECT c.name, c.is_public, COUNT(o.id), COALESCE(SUM(n.nar_size), 0), MAX(o.created_at), ''
         FROM cache c
         LEFT JOIN object o ON o.cache_id = c.id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.deleted_at IS NULL
         GROUP BY c.id
         ORDER BY c.name";
    let stmt_res = conn
        .prepare(sql_with_key)
        .or_else(|_| conn.prepare(sql_no_key));
    if let Ok(mut stmt) = stmt_res
        && let Ok(rows) = stmt.query_map([], |row| {
            let name: String = row.get(0)?;
            let count: i64 = row.get(2).unwrap_or(0);
            let bytes: i64 = row.get(3).unwrap_or(0);
            let keypair: String = row.get(5).unwrap_or_default();
            let pruned = is_pruned_cache(&name);
            Ok(CacheSummary {
                name,
                public_key: extract_public_key(&keypair),
                is_public: row.get::<_, i64>(1).unwrap_or(0) != 0,
                path_count: count.max(0) as u64,
                total_size_bytes: bytes.max(0) as u64,
                pin_count: 0,
                unpinned_count: 0,
                newest_push: row.get::<_, Option<String>>(4).ok().flatten(),
                pruned,
                ..CacheSummary::default()
            })
        })
    {
        for r in rows.flatten() {
            caches.push(r);
        }
    }

    let mut storage = CacheStorageOverview {
        gc_last: "not run since startup".to_owned(),
        free_disk_bytes: free_disk_bytes_for(db_path),
        ..CacheStorageOverview::default()
    };
    if let Ok((valid, deleted, bytes)) = conn.query_row(
        "SELECT
            COALESCE(SUM(CASE WHEN state = 'V' THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN state = 'D' THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN state = 'V' THEN COALESCE(file_size, chunk_size) ELSE 0 END), 0)
         FROM chunk",
        [],
        |r| {
            Ok((
                r.get::<_, i64>(0).unwrap_or(0),
                r.get::<_, i64>(1).unwrap_or(0),
                r.get::<_, i64>(2).unwrap_or(0),
            ))
        },
    ) {
        storage.valid_chunks = valid.max(0) as u64;
        storage.deleted_chunks = deleted.max(0) as u64;
        storage.stored_bytes = bytes.max(0) as u64;
    }

    let mut lfs = LfsOverview {
        enabled: true,
        object_count: 0,
        total_bytes: 0,
    };
    if let Ok((cnt, sz)) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(size), 0) FROM lfs_object",
        [],
        |r| {
            Ok((
                r.get::<_, i64>(0).unwrap_or(0),
                r.get::<_, i64>(1).unwrap_or(0),
            ))
        },
    ) {
        lfs.object_count = cnt.max(0) as u64;
        lfs.total_bytes = sz.max(0) as u64;
    }

    Ok((caches, storage, lfs))
}

fn read_bank_paths_with_pins(
    db_path: &Path,
    cache: &str,
    pins: &BTreeMap<String, RawPinRecord>,
) -> anyhow::Result<Vec<StorePathItem>> {
    let conn = open_readonly_sqlite(db_path)?;
    let objects = read_cache_objects_by_name(&conn, cache)?;
    let inferred_sys = infer_systems(&conn, pins);
    let (pinned_by, needed_by) = resolve_closure(&objects, pins);
    let pruned = is_pruned_cache(cache);
    let cutoff_secs = unix_now() - 86_400;

    let mut out = Vec::with_capacity(objects.len());
    for o in objects {
        let (hash, name) = split_store_path(&o.store_path);
        let p_holders = pinned_by.get(&o.store_path).cloned().unwrap_or_default();
        let n_holders = needed_by.get(&o.store_path).cloned().unwrap_or_default();
        let state = if !p_holders.is_empty() {
            PathRetentionState::Pinned
        } else if !n_holders.is_empty() {
            PathRetentionState::Needed
        } else if !pruned {
            PathRetentionState::Kept
        } else if parse_iso_to_epoch(&o.created_at).unwrap_or(0) < cutoff_secs {
            PathRetentionState::Unpinned
        } else {
            PathRetentionState::New
        };
        let held_by_pins = if !p_holders.is_empty() {
            p_holders
        } else {
            n_holders
        };
        let system = if !o.system.is_empty() {
            o.system
        } else {
            inferred_sys
                .get(store_path_base(&o.store_path))
                .cloned()
                .unwrap_or_default()
        };
        out.push(StorePathItem {
            store_path: o.store_path,
            hash,
            name,
            nar_size_bytes: o.nar_size,
            created_at: o.created_at,
            state: Some(state),
            held_by_pins,
            system,
        });
    }
    Ok(out)
}

/// Reads store paths for a cache directly from `bank`'s read-only SQLite DB.
pub fn read_bank_paths(db_path: &Path, cache: &str) -> anyhow::Result<Vec<StorePathItem>> {
    read_bank_paths_with_pins(db_path, cache, &BTreeMap::new())
}

/// Reads the token ledger directly from `bank`'s read-only SQLite DB.
pub fn read_bank_tokens(db_path: &Path) -> anyhow::Result<Vec<IssuedToken>> {
    let conn = open_readonly_sqlite(db_path)?;
    let mut out = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT jti, name, subject, expires_at, revoked, created_at
         FROM token
         ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        let raw_name: String = row.get(1).unwrap_or_default();
        let created_at: String = row.get::<_, String>(5).unwrap_or_default();
        let expires_at: Option<String> = row.get::<_, Option<String>>(3).ok().flatten();
        let (cache, access, parsed_val, created_by) = parse_token_label(&raw_name);
        let validity = if !parsed_val.is_empty() {
            parsed_val
        } else {
            derive_validity(&created_at, expires_at.as_deref())
        };
        Ok(IssuedToken {
            id: row.get(0)?,
            cache,
            sub: row.get(2).unwrap_or_default(),
            access,
            validity,
            created_at,
            created_by,
            expires_at,
            revoked: row.get::<_, i64>(4).unwrap_or(0) != 0,
        })
    })?;
    for r in rows.flatten() {
        out.push(r);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RawPinRecord {
    #[serde(rename = "storePath", alias = "store_path", default)]
    store_path: String,
    #[serde(default)]
    updated: String,
    #[serde(default = "default_pin_source")]
    source: String,
    #[serde(skip)]
    cache_hint: Option<String>,
    #[serde(skip)]
    updated_by: Option<String>,
}

fn default_pin_source() -> String {
    "api".to_owned()
}

fn read_pins_json(path: Option<&Path>) -> BTreeMap<String, RawPinRecord> {
    let Some(p) = path else {
        return BTreeMap::new();
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, RawPinRecord>>(&raw).unwrap_or_default()
}

fn write_pins_json_atomic(
    path: &Path,
    pins: &BTreeMap<String, RawPinRecord>,
) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut bytes = serde_json::to_vec_pretty(pins)?;
    bytes.push(b'\n');
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn read_caches_by_path(
    db_path: Option<&Path>,
    include_private: bool,
) -> anyhow::Result<BTreeMap<String, BTreeSet<String>>> {
    let mut held: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let Some(p) = db_path else {
        return Ok(held);
    };
    if !p.is_file() {
        return Ok(held);
    }
    let conn = open_readonly_sqlite(p)?;
    let sql = if include_private {
        "SELECT c.name, o.store_path
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         WHERE c.deleted_at IS NULL"
    } else {
        "SELECT c.name, o.store_path
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         WHERE c.deleted_at IS NULL AND c.is_public = 1"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows.flatten() {
        held.entry(row.1).or_default().insert(row.0);
    }
    Ok(held)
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

fn utc_now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn utc_now_minute() -> String {
    let iso = utc_now_rfc3339();
    iso[..16].replace('T', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cachix_pins_export_and_write_roundtrip() {
        let dir = std::env::temp_dir().join(format!("halo-bank-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("server.db");
        let pins_path = dir.join("pins.json");

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE cache (id INTEGER PRIMARY KEY, name TEXT NOT NULL, is_public INTEGER NOT NULL, deleted_at TEXT);
             CREATE TABLE object (id INTEGER PRIMARY KEY, cache_id INTEGER NOT NULL, store_path TEXT NOT NULL);
             INSERT INTO cache (id, name, is_public, deleted_at) VALUES (1, 'bresilla', 1, NULL), (2, 'private', 0, NULL);
             INSERT INTO object (id, cache_id, store_path) VALUES (1, 1, '/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-halo-0.1.1');
             INSERT INTO object (id, cache_id, store_path) VALUES (2, 2, '/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-secret-1.0');",
        )
        .unwrap();
        drop(conn);

        let backend = BankBackend::new(
            reqwest::Client::new(),
            "http://127.0.0.1:8081".to_owned(),
            None,
            TokenFileLoader::new(None),
            Some(db_path),
            "bank".to_owned(),
            None,
            None,
            Some(pins_path.clone()),
            Some("secret-pin-tok".to_owned()),
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 16),
        );

        assert!(
            backend
                .has_store_path("/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-halo-0.1.1")
                .unwrap()
        );
        assert!(
            !backend
                .has_store_path("/nix/store/cccccccccccccccccccccccccccccccc-missing-1.0")
                .unwrap()
        );

        backend
            .write_pin_record(
                "halo-x86_64-linux",
                "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-halo-0.1.1",
                "ci-token",
            )
            .await
            .unwrap();
        backend
            .write_pin_record(
                "priv-pin",
                "/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-secret-1.0",
                "ci-token",
            )
            .await
            .unwrap();

        let exported = backend.export_cachix_pins().unwrap();
        assert_eq!(exported.len(), 1);
        assert_eq!(exported[0].name, "halo-x86_64-linux");
        assert_eq!(
            exported[0].last_revision.store_path,
            "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-halo-0.1.1"
        );
        assert_eq!(exported[0].caches, vec!["bresilla".to_owned()]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn closure_resolution_retention_system_inference_and_delete_guards() {
        let dir = std::env::temp_dir().join(format!("halo-bank-closure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("server.db");
        let pins_path = dir.join("pins.json");

        let root_path = "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-eva-1.0";
        let dep_path = "/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-wayland-libs-1.23";
        let old_path = "/nix/store/cccccccccccccccccccccccccccccccc-stale-build";
        let fresh_path = "/nix/store/dddddddddddddddddddddddddddddddd-fresh-build";
        let fresh_ts = utc_now_rfc3339();

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE cache (id INTEGER PRIMARY KEY, name TEXT NOT NULL, keypair TEXT, is_public INTEGER NOT NULL, deleted_at TEXT);
             CREATE TABLE nar (id INTEGER PRIMARY KEY, nar_size INTEGER NOT NULL);
             CREATE TABLE object (id INTEGER PRIMARY KEY, cache_id INTEGER NOT NULL, nar_id INTEGER, store_path TEXT NOT NULL, \"references\" TEXT, system TEXT, created_at TEXT);
             CREATE TABLE chunk (id INTEGER PRIMARY KEY, state TEXT, chunk_size INTEGER, file_size INTEGER);
             INSERT INTO cache (id, name, keypair, is_public, deleted_at) VALUES (1, 'bresilla', '', 1, NULL);
             INSERT INTO nar (id, nar_size) VALUES (1, 1000), (2, 2000), (3, 3000), (4, 4000);
             INSERT INTO chunk (id, state, chunk_size, file_size) VALUES (1, 'V', 4096, 2048), (2, 'D', 4096, 1024);",
        )
        .unwrap();
        let refs_json = serde_json::to_string(&vec![dep_path]).unwrap();
        conn.execute(
            "INSERT INTO object (id, cache_id, nar_id, store_path, \"references\", system, created_at) VALUES (1, 1, 1, ?1, ?2, '', '2025-01-01T00:00:00Z')",
            params![root_path, refs_json],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object (id, cache_id, nar_id, store_path, \"references\", system, created_at) VALUES (2, 1, 2, ?1, '[]', '', '2025-01-01T00:00:00Z')",
            params![dep_path],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object (id, cache_id, nar_id, store_path, \"references\", system, created_at) VALUES (3, 1, 3, ?1, '[]', 'aarch64-linux', '2025-01-01T00:00:00Z')",
            params![old_path],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object (id, cache_id, nar_id, store_path, \"references\", system, created_at) VALUES (4, 1, 4, ?1, '[]', 'x86_64-linux', ?2)",
            params![fresh_path, fresh_ts],
        )
        .unwrap();
        drop(conn);

        std::fs::write(
            &pins_path,
            serde_json::json!({
                "eva-x86_64-linux": {
                    "storePath": root_path,
                    "source": "api",
                    "updated": "2026-12-07T09:00:00Z"
                }
            })
            .to_string(),
        )
        .unwrap();

        let backend = BankBackend::new(
            reqwest::Client::new(),
            "http://127.0.0.1:1".to_owned(),
            None,
            TokenFileLoader::new(None),
            Some(db_path),
            "bank".to_owned(),
            None,
            None,
            Some(pins_path),
            Some("super-secret-pin-token".to_owned()),
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 16),
        );

        let ov = backend.overview().await.unwrap();
        assert_eq!(ov.caches.len(), 1);
        assert_eq!(ov.caches[0].pin_count, 1);
        assert_eq!(ov.caches[0].unpinned_count, 1);
        assert!(ov.storage.free_disk_bytes > 0);
        assert!(ov.storage.pin_token_set);
        assert_eq!(ov.pins.len(), 1);
        assert_eq!(ov.pins[0].closure_count, 2);
        assert_eq!(ov.pins[0].caches, vec!["bresilla".to_owned()]);

        let list = backend
            .list_paths("bresilla", None, None, None, 1)
            .await
            .unwrap();
        assert_eq!(list.total, 4);
        assert_eq!(list.counts.get("pinned"), Some(&1));
        assert_eq!(list.counts.get("needed"), Some(&1));
        assert_eq!(list.counts.get("unpinned"), Some(&1));
        assert_eq!(list.counts.get("new"), Some(&1));

        let dep = list
            .items
            .iter()
            .find(|i| i.store_path == dep_path)
            .unwrap();
        assert_eq!(dep.state, Some(PathRetentionState::Needed));
        assert_eq!(dep.held_by_pins, vec!["eva-x86_64-linux".to_owned()]);
        assert_eq!(dep.system, "x86_64-linux");

        let by_pin_q = backend
            .list_paths("bresilla", None, None, Some("eva-x86_64"), 1)
            .await
            .unwrap();
        assert_eq!(by_pin_q.total, 2);

        let by_sys = backend
            .list_paths("bresilla", None, Some("aarch64-linux"), None, 1)
            .await
            .unwrap();
        assert_eq!(by_sys.total, 1);
        assert_eq!(by_sys.items[0].store_path, old_path);

        assert_eq!(
            backend
                .delete_path("bresilla", root_path)
                .await
                .unwrap_err()
                .0
                .status,
            409
        );
        assert_eq!(
            backend
                .delete_path("bresilla", dep_path)
                .await
                .unwrap_err()
                .0
                .status,
            409
        );
        assert_eq!(
            backend.delete_cache("bresilla").await.unwrap_err().0.status,
            409
        );

        backend.delete_path("bresilla", old_path).await.unwrap();
        let after = backend
            .list_paths("bresilla", None, None, None, 1)
            .await
            .unwrap();
        assert_eq!(after.total, 3);

        let masked = backend.pin_token_status(false);
        assert!(masked.configured);
        assert_eq!(masked.masked, "••••••••oken");
        assert!(masked.token.is_none());

        let revealed = backend.pin_token_status(true);
        assert_eq!(revealed.token.as_deref(), Some("super-secret-pin-token"));

        let _ = std::fs::remove_dir_all(&dir);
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
    async fn create_cache_sends_full_attic_payload_and_prune_respects_closures() {
        let dir = std::env::temp_dir().join(format!("halo-bank-create-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("server.db");
        let pins_path = dir.join("pins.json");

        let captured: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let cap_clone = captured.clone();
        let app = Router::new().route(
            "/_api/v1/cache-config/{name}",
            post(move |Json(body): Json<serde_json::Value>| {
                let cap = cap_clone.clone();
                async move {
                    *cap.lock().unwrap() = Some(body);
                    StatusCode::OK
                }
            })
            .patch(|| async { StatusCode::OK }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let root_path = "/nix/store/11111111111111111111111111111111-root-1.0";
        let dep_path = "/nix/store/22222222222222222222222222222222-dep-1.0";
        let old_path = "/nix/store/33333333333333333333333333333333-old-1.0";
        let fresh_path = "/nix/store/44444444444444444444444444444444-fresh-1.0";

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE cache (id INTEGER PRIMARY KEY, name TEXT NOT NULL, keypair TEXT, is_public INTEGER NOT NULL, deleted_at TEXT);
             CREATE TABLE nar (id INTEGER PRIMARY KEY, nar_size INTEGER NOT NULL);
             CREATE TABLE object (id INTEGER PRIMARY KEY, cache_id INTEGER NOT NULL, nar_id INTEGER, store_path TEXT NOT NULL, \"references\" TEXT, system TEXT, created_at TEXT);
             INSERT INTO cache (id, name, keypair, is_public, deleted_at) VALUES (1, 'bresilla', '', 1, NULL);
             INSERT INTO nar (id, nar_size) VALUES (1, 100), (2, 100), (3, 100), (4, 100);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object VALUES (1, 1, 1, ?1, ?2, '', '2025-01-01T00:00:00Z')",
            params![root_path, serde_json::to_string(&vec![dep_path]).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object VALUES (2, 1, 2, ?1, '[]', '', '2025-01-01T00:00:00Z')",
            params![dep_path],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object VALUES (3, 1, 3, ?1, '[]', '', '2025-01-01T00:00:00Z')",
            params![old_path],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object VALUES (4, 1, 4, ?1, '[]', '', ?2)",
            params![fresh_path, utc_now_rfc3339()],
        )
        .unwrap();
        drop(conn);

        std::fs::write(
            &pins_path,
            serde_json::json!({
                "root-x86_64-linux": {
                    "storePath": root_path,
                    "source": "api",
                    "updated": "2026-12-07T09:00:00Z"
                }
            })
            .to_string(),
        )
        .unwrap();

        let backend = BankBackend::new(
            reqwest::Client::new(),
            format!("http://{addr}"),
            None,
            TokenFileLoader::new(None),
            Some(db_path),
            "bank".to_owned(),
            None,
            None,
            Some(pins_path),
            None,
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 16),
        );

        backend
            .create_cache(&CreateCacheReq {
                name: "staging".to_owned(),
                is_public: false,
            })
            .await
            .unwrap();
        let body = captured.lock().unwrap().clone().unwrap();
        assert_eq!(body["keypair"], "Generate");
        assert_eq!(body["is_public"], false);
        assert_eq!(body["store_dir"], "/nix/store");
        assert_eq!(body["priority"], 41);
        assert_eq!(
            body["upstream_cache_key_names"],
            serde_json::json!(["cache.nixos.org-1"])
        );

        backend.update_cache("staging", true).await.unwrap();

        let pruned = backend.prune_unpinned(Some("bresilla")).await.unwrap();
        assert_eq!(pruned, 1);
        let remaining = backend
            .list_paths("bresilla", None, None, None, 1)
            .await
            .unwrap();
        assert_eq!(remaining.total, 3);
        assert!(remaining.items.iter().all(|i| i.store_path != old_path));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn oci_sqlite_discovery_artifacts_parsing_path_detail_analytics_and_metrics() {
        let dir = std::env::temp_dir().join(format!("halo-bank-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("server.db");
        let pins_path = dir.join("pins.json");

        let patch_captured: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let rev_captured: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let ssh_query: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let pc = patch_captured.clone();
        let rc = rev_captured.clone();
        let sq = ssh_query.clone();

        let app = Router::new()
            .route(
                "/bresilla/artifacts",
                get(|| async {
                    Json(serde_json::json!([
                        {
                            "path": "ci/build.tar.zst",
                            "kind": "ci",
                            "sha256": "aaaa",
                            "blake3": "bbbb",
                            "size": 2048,
                            "content_type": "application/zstd",
                            "repo": "bresilla/halo",
                            "ref": "main",
                            "platform": "x86_64-linux",
                            "metadata": {"run": 42},
                            "signature": "bresilla:sig123",
                            "immutable": true,
                            "expires_at": "2027-01-01T00:00:00Z",
                            "created_by": "ci-bot",
                            "created_at": "2026-12-10T10:00:00Z",
                            "url": "https://bank.bresilla.com/bresilla/files/ci/build.tar.zst"
                        }
                    ]))
                }),
            )
            .route(
                "/metrics",
                get(|| async {
                    "bank_uptime_seconds 3600.4\nbank_http_requests_total{status_class=\"2xx\"} 120\nbank_http_requests_total{status_class=\"4xx\"} 7\nbank_http_requests_total{status_class=\"5xx\"} 1\nbank_caches_total 2\nbank_blobs_total 5\nbank_artifacts_total 3\nbank_revoked_tokens_total 4\n"
                }),
            )
            .route(
                "/bresilla/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.narinfo",
                get(|| async { "StorePath: /nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-app-1.0\nNarSize: 10000\n" }),
            )
            .route(
                "/_api/v1/cache-config/{name}",
                patch(move |Json(body): Json<serde_json::Value>| {
                    let cap = pc.clone();
                    async move {
                        *cap.lock().unwrap() = Some(body);
                        StatusCode::OK
                    }
                }),
            )
            .route(
                "/api/v1/internal/revocations",
                post(move |Json(body): Json<serde_json::Value>| {
                    let cap = rc.clone();
                    async move {
                        *cap.lock().unwrap() = Some(body);
                        StatusCode::OK
                    }
                }),
            )
            .route(
                "/api/v1/auth/ssh-keys",
                get(move |req: axum::extract::Request| {
                    let cap = sq.clone();
                    async move {
                        *cap.lock().unwrap() = req.uri().query().map(str::to_owned);
                        Json(serde_json::json!({
                            "ssh_keys": [
                                {
                                    "id": "k1",
                                    "name": "laptop",
                                    "fingerprint": "SHA256:abc",
                                    "subject": "bresilla",
                                    "admin": true,
                                    "created_at": "2026-12-10T00:00:00Z"
                                }
                            ]
                        }))
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let root_path = "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-app-1.0";
        let dep_path = "/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-lib-2.0";

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE cache (id INTEGER PRIMARY KEY, name TEXT NOT NULL, keypair TEXT, is_public INTEGER NOT NULL, deleted_at TEXT, priority INTEGER, store_dir TEXT, upstream_cache_key_names TEXT, retention_period INTEGER);
             CREATE TABLE nar (id INTEGER PRIMARY KEY, nar_hash TEXT, nar_size INTEGER NOT NULL, compression TEXT, num_chunks INTEGER);
             CREATE TABLE chunk (id INTEGER PRIMARY KEY, state TEXT, chunk_size INTEGER, file_size INTEGER);
             CREATE TABLE chunkref (id INTEGER PRIMARY KEY, nar_id INTEGER NOT NULL, seq INTEGER NOT NULL, chunk_id INTEGER);
             CREATE TABLE object (id INTEGER PRIMARY KEY, cache_id INTEGER NOT NULL, nar_id INTEGER, store_path TEXT NOT NULL, \"references\" TEXT, system TEXT, deriver TEXT, sigs TEXT, ca TEXT, created_by TEXT, created_at TEXT, last_accessed_at TEXT);
             CREATE TABLE blob (id INTEGER PRIMARY KEY, state TEXT, sha256 TEXT, blake3 TEXT, size INTEGER);
             CREATE TABLE oci_manifest (id INTEGER PRIMARY KEY, cache_id INTEGER, repository TEXT, digest TEXT, media_type TEXT, blob_id INTEGER, referenced_blob_ids_json TEXT, subject_digest TEXT, created_by TEXT, created_at TEXT);
             CREATE TABLE oci_tag (id INTEGER PRIMARY KEY, cache_id INTEGER, repository TEXT, tag TEXT, manifest_id INTEGER, updated_by TEXT, updated_at TEXT);
             CREATE TABLE oci_manifest_blob (manifest_id INTEGER, blob_id INTEGER);
             CREATE TABLE lfs_object (id INTEGER PRIMARY KEY, cache_id INTEGER, repo TEXT, oid TEXT, blob_id INTEGER, size INTEGER, created_by TEXT, created_at TEXT);

             INSERT INTO cache VALUES (1, 'bresilla', '', 1, NULL, 40, '/nix/store', '[\"cache.nixos.org-1\"]', 86400);
             INSERT INTO nar VALUES (1, 'sha256:1111', 10000, 'zstd', 1), (2, 'sha256:2222', 4000, 'zstd', 1);
             INSERT INTO chunk VALUES (1, 'V', 10000, 2500), (2, 'V', 4000, 1500);
             INSERT INTO chunkref VALUES (1, 1, 0, 1), (2, 2, 0, 2);
             INSERT INTO blob VALUES (1, 'V', 'm1', 'b1', 512), (2, 'V', 'l1', 'b2', 4096);
             INSERT INTO oci_manifest VALUES (1, 1, 'bresilla/halo', 'sha256:deadbeef', 'application/vnd.oci.image.manifest.v1+json', 1, '[2]', NULL, 'ci', '2026-12-12T00:00:00Z');
             INSERT INTO oci_tag VALUES (1, 1, 'bresilla/halo', 'latest', 1, 'ci', '2026-12-12T00:00:00Z');
             INSERT INTO oci_manifest_blob VALUES (1, 2);
             INSERT INTO lfs_object VALUES (1, 1, 'bresilla/assets', '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', 2, 4096, 'bresilla', '2026-12-12T00:00:00Z');",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object VALUES (1, 1, 1, ?1, ?2, 'x86_64-linux', '/nix/store/xxx.drv', '[\"bresilla:sig\"]', NULL, 'ci', '2026-12-12T00:00:00Z', '2026-12-13T00:00:00Z')",
            params![root_path, serde_json::to_string(&vec![dep_path]).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO object VALUES (2, 1, 2, ?1, '[]', 'x86_64-linux', NULL, '[]', NULL, 'ci', '2025-01-01T00:00:00Z', NULL)",
            params![dep_path],
        )
        .unwrap();
        drop(conn);

        std::fs::write(
            &pins_path,
            serde_json::json!({
                "app-pin": { "storePath": root_path, "source": "api", "updated": "2026-12-12T00:00:00Z" }
            })
            .to_string(),
        )
        .unwrap();

        let backend = BankBackend::new(
            reqwest::Client::new(),
            format!("http://{addr}"),
            None,
            TokenFileLoader::new(None),
            Some(db_path),
            "bank".to_owned(),
            None,
            None,
            Some(pins_path),
            None,
            TokenFileLoader::new(None),
            BffCache::new(Duration::from_secs(5), 16),
        );

        let ov = backend.overview().await.unwrap();
        assert_eq!(ov.oci_repos.len(), 1);
        assert_eq!(ov.oci_repos[0].cache, "bresilla");
        assert_eq!(ov.oci_repos[0].name, "bresilla/halo");
        assert_eq!(ov.oci_repos[0].tags, vec!["latest".to_owned()]);
        assert_eq!(ov.oci_repos[0].total_bytes, 4608);

        assert_eq!(ov.artifacts.len(), 1);
        assert_eq!(ov.artifacts[0].created_at, "2026-12-10T10:00:00Z");
        assert_eq!(ov.artifacts[0].blake3, "bbbb");
        assert_eq!(ov.artifacts[0].kind, "ci");
        assert!(ov.artifacts[0].immutable);
        assert_eq!(ov.artifacts[0].git_ref.as_deref(), Some("main"));

        assert_eq!(ov.analytics.uncompressed_nar_bytes, 14000);
        assert_eq!(ov.analytics.compressed_chunk_bytes, 4000);
        assert_eq!(ov.analytics.top_paths.len(), 2);
        assert_eq!(ov.analytics.top_paths[0].store_path, root_path);

        let m = ov.metrics.unwrap();
        assert_eq!(m.uptime_secs, 3600);
        assert_eq!(m.http_2xx, 120);
        assert_eq!(m.http_4xx, 7);
        assert_eq!(m.revoked_tokens_total, 4);

        let detail = backend.get_path_detail("bresilla", dep_path).await.unwrap();
        assert_eq!(detail.compressed_size, 1500);
        assert_eq!(detail.referrers, vec![root_path.to_owned()]);
        assert_eq!(detail.held_by_pins, vec!["app-pin".to_owned()]);

        let root_detail = backend
            .get_path_detail("bresilla", root_path)
            .await
            .unwrap();
        assert!(root_detail.raw_narinfo.unwrap().contains("NarSize: 10000"));
        assert_eq!(root_detail.compressed_size, 2500);

        let oci_list = backend.list_oci("bresilla");
        assert_eq!(oci_list.repos.len(), 1);
        assert_eq!(oci_list.repos[0].manifests[0].layer_count, 1);

        let lfs_list = backend.list_cache_lfs("bresilla");
        assert_eq!(lfs_list.objects.len(), 1);
        assert_eq!(lfs_list.total_bytes, 4096);

        backend
            .configure_cache(
                "bresilla",
                &UpdateCacheReq {
                    priority: Some(30),
                    retention_period: Some(CacheRetentionConfig::Period(604_800)),
                    rotate_keypair: true,
                    ..UpdateCacheReq::default()
                },
            )
            .await
            .unwrap();
        let patched = patch_captured.lock().unwrap().clone().unwrap();
        assert_eq!(patched["priority"], 30);
        assert_eq!(
            patched["retention_period"],
            serde_json::json!({"Period": 604800})
        );
        assert_eq!(patched["keypair"], "Generate");

        backend
            .revoke_external_jti(&RevokeJtiReq {
                jti: "ext-jti-9".to_owned(),
                subject: Some("alice".to_owned()),
                expires_at: None,
            })
            .await
            .unwrap();
        let rev = rev_captured.lock().unwrap().clone().unwrap();
        assert_eq!(rev["jti"], "ext-jti-9");
        assert_eq!(rev["revoked"], true);

        let mut admin_id = Identity {
            user: Some("bresilla".to_owned()),
            ..Identity::default()
        };
        admin_id.roles.insert("admin".to_owned());
        let keys = backend.list_bank_ssh_keys(&admin_id).await.unwrap();
        assert_eq!(ssh_query.lock().unwrap().as_deref(), Some("subject=all"));
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].subject, "bresilla");
        assert!(keys[0].admin);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

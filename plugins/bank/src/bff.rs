//! BFF plugin & pooled HTTP client with Host header, SQLite pins migration, tokens, and GC for `bank`.

use crate::protocol::{
    ArtifactEntry, BankOverview, CacheStorageOverview, CacheSummary, CreateBankTokenReq,
    CreateCacheReq, CreatedBankToken, IssuedToken, LfsOverview, OciRepoSummary, PathListResult,
    PinEntry, PutPinReq, StorePathItem,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use halo_core::format::{
    split_store_path, validate_cache_name, validate_pin_name, validate_store_path,
};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    check_readyz, env_cred_or_path, env_path, env_str, fetch_readyz, proxy_add_ssh_key,
    proxy_delete_ssh_key, proxy_list_ssh_keys, send_json_with_token, send_text_with_token,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem, routes::encode_segment,
};
use reqwest::Method;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct BankPluginConfig {
    pub url: String,
    pub host: Option<String>,
    pub token_file: Option<PathBuf>,
    pub server_db: Option<PathBuf>,
    pub admin_bin: String,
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
            admin_bin: "bank".to_owned(),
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
        if let Some(v) = env_str("BANK_URL") {
            cfg.url = v;
        }
        cfg.host = env_str("BANK_HOST");
        cfg.token_file = env_cred_or_path("BANK_TOKEN_FILE", "bank-token");
        cfg.server_db = env_path("BANK_DB_PATH")
            .or_else(|| env_path("ATTICD_DB_PATH"))
            .or_else(|| {
                let atticd = PathBuf::from("/var/lib/atticd/server.db");
                if atticd.is_file() {
                    return Some(atticd);
                }
                let bank = PathBuf::from("/var/lib/bank/server.db");
                if bank.is_file() { Some(bank) } else { None }
            });
        if let Some(v) = env_str("BANK_BIN") {
            cfg.admin_bin = v;
        }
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
            .route("/bff/v1/bank/caches", post(bank_create_cache))
            .route("/bff/v1/bank/caches/{cache}", delete(bank_delete_cache))
            .route("/bff/v1/bank/caches/{cache}/paths", get(bank_paths))
            .route("/bff/v1/bank/pins", put(bank_put_pin))
            .route("/bff/v1/bank/pins/{cache}/{name}", delete(bank_delete_pin))
            .route(
                "/bff/v1/bank/tokens",
                get(bank_list_tokens).post(bank_create_token),
            )
            .route("/bff/v1/bank/tokens/{id}", delete(bank_revoke_token))
            .route("/bff/v1/bank/gc", post(bank_trigger_gc))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        Box::pin(async move {
            let url = format!("{}/readyz", self.config.url.trim_end_matches('/'));
            let status = check_readyz(&self.http, &url).await;
            ("bank".to_owned(), status)
        })
    }

    fn list_ssh_keys(&self, _id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(async move {
            let hdrs = self.extra_headers();
            proxy_list_ssh_keys(&self.http, &self.token, &self.config.url, &hdrs).await
        }))
    }

    fn add_ssh_key(
        &self,
        _id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            let hdrs = self.extra_headers();
            proxy_add_ssh_key(&self.http, &self.token, &self.config.url, &req, &hdrs).await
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

async fn bank_overview(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<BankOverview>> {
    let is_admin = state.host.identity(&headers).is_admin_for("bank");
    let mut ov = state.backend.overview().await?;
    if !is_admin {
        ov.caches.retain(|c| c.is_public);
        let public_names: BTreeSet<&str> = ov.caches.iter().map(|c| c.name.as_str()).collect();
        ov.pins.retain(|p| public_names.contains(p.cache.as_str()));
        ov.artifacts
            .retain(|a| public_names.contains(a.cache.as_str()));
    }
    Ok(Json(ov))
}

#[derive(Deserialize)]
struct BankPathsQuery {
    #[serde(default)]
    state: Option<String>,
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
    let is_admin = state.host.identity(&headers).is_admin_for("bank");
    if !is_admin {
        let ov = state.backend.overview().await?;
        let is_public = ov
            .caches
            .iter()
            .find(|c| c.name == cache)
            .is_some_and(|c| c.is_public);
        if !is_public {
            let _ = state.host.require_admin(&headers, "bank")?;
        }
    }
    Ok(Json(
        state
            .backend
            .list_paths(&cache, q.state.as_deref(), q.q.as_deref(), q.page)
            .await?,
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

async fn bank_delete_cache(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(cache): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.delete_cache(&cache).await?))
}

async fn bank_put_pin(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PutPinReq>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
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
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_pin(&cache, &name).await?))
}

async fn bank_list_tokens(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<IssuedToken>>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.list_tokens().await?))
}

async fn bank_create_token(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBankTokenReq>,
) -> BffResult<Json<CreatedBankToken>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.create_token(&req).await?))
}

async fn bank_revoke_token(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.revoke_token(&id).await?))
}

async fn bank_trigger_gc(
    State(state): State<Arc<BankRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "bank")?;
    Ok(Json(state.backend.trigger_gc().await?))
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

pub struct BankBackend {
    http: reqwest::Client,
    base_url: String,
    host_header: Option<String>,
    token: TokenFileLoader,
    server_db: Option<PathBuf>,
    admin_bin: String,
    server_config: Option<PathBuf>,
    pins_db: Option<Mutex<Connection>>,
    pins_json: Option<PathBuf>,
    pins_lock: Mutex<()>,
    pin_token_env: Option<String>,
    pin_token_file: TokenFileLoader,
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
            admin_bin,
            server_config,
            pins_db,
            pins_json: legacy_pins_json,
            pins_lock: Mutex::new(()),
            pin_token_env,
            pin_token_file,
            cache,
        }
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

    pub fn has_store_path(&self, store_path: &str) -> anyhow::Result<bool> {
        let Some(db_path) = &self.server_db else {
            return Ok(false);
        };
        if !db_path.is_file() {
            return Ok(false);
        }
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let _ = conn.busy_timeout(Duration::from_secs(15));
        let mut stmt = conn.prepare(
            "SELECT 1 FROM object o JOIN cache c ON c.id = o.cache_id
             WHERE c.deleted_at IS NULL AND o.store_path = ?1 LIMIT 1",
        )?;
        Ok(stmt.exists(params![store_path])?)
    }

    pub fn export_cachix_pins(&self) -> anyhow::Result<Vec<CachixPin>> {
        let pins = read_pins_json(self.pins_json.as_deref());
        let held = read_public_caches_by_path(self.server_db.as_deref())?;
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
                },
            );
            write_pins_json_atomic(pins_path, &pins)?;
        }
        if let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
        {
            let cache_name = read_public_caches_by_path(self.server_db.as_deref())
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

    pub async fn overview(&self) -> BffResult<BankOverview> {
        const KEY: &str = "bank:overview";
        if let Some(ov) = self.cache.get_json::<BankOverview>(KEY).await {
            return Ok(ov);
        }
        let hdrs = self.extra_headers();
        let readyz = fetch_readyz(&self.http, &self.base_url, "bank").await;
        let (mut caches, storage, lfs) = if let Some(db_path) = &self.server_db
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

        let pins = self.list_pins(&caches).await;
        for c in &mut caches {
            let pcount = pins.iter().filter(|p| p.cache == c.name).count() as u64;
            c.pin_count = pcount;
            c.unpinned_count = if c.pruned {
                c.path_count.saturating_sub(pcount)
            } else {
                0
            };
        }
        let mut artifacts = Vec::new();
        for c in caches.iter().take(8) {
            let url = format!("{}/{}/artifacts", self.base_url, encode_segment(&c.name));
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
                for a in arr {
                    artifacts.push(ArtifactEntry {
                        cache: c.name.clone(),
                        path: a
                            .get("path")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        size_bytes: a
                            .get("size_bytes")
                            .or_else(|| a.get("size"))
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0),
                        sha256: a
                            .get("sha256")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        updated_at: a
                            .get("updated_at")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                    });
                }
            }
        }

        let oci_repos = match send_json_with_token::<serde_json::Value>(
            &self.http,
            &self.token,
            Method::GET,
            &format!("{}/v2/_catalog", self.base_url),
            None,
            &hdrs,
        )
        .await
        {
            Ok(val) => val
                .get("repositories")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(|name| OciRepoSummary {
                            name: name.to_owned(),
                            tags: Vec::new(),
                            manifest_count: 0,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        let ov = BankOverview {
            caches,
            pins,
            storage,
            artifacts,
            oci_repos,
            lfs,
            readyz,
        };
        self.cache.put_json(KEY, &ov).await;
        Ok(ov)
    }

    async fn list_pins(&self, caches: &[CacheSummary]) -> Vec<PinEntry> {
        let hdrs = self.extra_headers();
        let mut out = Vec::new();
        let targets: Vec<String> = if caches.is_empty() {
            vec!["packages".to_owned()]
        } else {
            caches.iter().map(|c| c.name.clone()).collect()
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
                    out.push(PinEntry {
                        name,
                        store_path: rec
                            .get("storePath")
                            .or_else(|| rec.get("store_path"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        cache: cache.clone(),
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
                            .map(str::to_owned),
                        closure_count: 0,
                    });
                }
            }
        }
        if out.is_empty() {
            let pins_map = read_pins_json(self.pins_json.as_deref());
            if !pins_map.is_empty() {
                let held =
                    read_public_caches_by_path(self.server_db.as_deref()).unwrap_or_default();
                for (name, rec) in pins_map {
                    if rec.store_path.is_empty() {
                        continue;
                    }
                    let cache_name = held
                        .get(&rec.store_path)
                        .and_then(|s| s.iter().next().cloned())
                        .unwrap_or_else(|| "packages".to_owned());
                    out.push(PinEntry {
                        name,
                        store_path: rec.store_path,
                        cache: cache_name,
                        source: rec.source,
                        updated_at: rec.updated,
                        updated_by: None,
                        closure_count: 0,
                    });
                }
            }
        }
        if out.is_empty()
            && let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
            && let Ok(mut stmt) = conn.prepare(
                "SELECT cache, name, store_path, source, updated_at, updated_by FROM pins ORDER BY cache, name",
            )
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok(PinEntry {
                    cache: row.get(0)?,
                    name: row.get(1)?,
                    store_path: row.get(2)?,
                    source: row.get(3)?,
                    updated_at: row.get(4)?,
                    updated_by: row.get(5)?,
                    closure_count: 0,
                })
            })
        {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    pub async fn list_paths(
        &self,
        cache: &str,
        state_filter: Option<&str>,
        query: Option<&str>,
        page: usize,
    ) -> BffResult<PathListResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let raw_items = if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            read_bank_paths(db_path, cache)
                .map_err(|e| BffError::internal(format!("bank sqlite read failed: {e}")))?
        } else {
            Vec::new()
        };
        let q = query.unwrap_or("").trim().to_ascii_lowercase();
        let mut counts = BTreeMap::new();
        let mut systems_set = std::collections::BTreeSet::new();
        for item in &raw_items {
            if !item.system.is_empty() {
                systems_set.insert(item.system.clone());
            }
            let st_key = item
                .state
                .map(|s| format!("{s:?}").to_ascii_lowercase())
                .unwrap_or_else(|| "unpinned".to_owned());
            *counts.entry(st_key).or_insert(0usize) += 1;
        }
        let mut items: Vec<StorePathItem> = raw_items
            .into_iter()
            .filter(|item| {
                (q.is_empty() || item.store_path.to_ascii_lowercase().contains(&q))
                    && state_filter.is_none_or(|sf| {
                        sf == "all"
                            || item
                                .state
                                .map(|st| format!("{st:?}").eq_ignore_ascii_case(sf))
                                .unwrap_or(sf.eq_ignore_ascii_case("unpinned"))
                    })
            })
            .collect();
        let total = items.len();
        let per_page = 50usize;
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

    pub async fn create_cache(&self, req: &CreateCacheReq) -> BffResult<ActionResult> {
        if !validate_cache_name(&req.name) {
            return Err(BffError::bad_request("invalid cache name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/_api/v1/cache-config/{}",
            self.base_url,
            encode_segment(&req.name)
        );
        let body = serde_json::json!({ "is_public": req.is_public });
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
            message: format!("cache '{}' created", req.name),
            redirect: None,
        })
    }

    pub async fn delete_cache(&self, cache: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) {
            return Err(BffError::bad_request("invalid cache name"));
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
            message: format!("cache '{cache}' deleted"),
            redirect: None,
        })
    }

    pub async fn put_pin(&self, req: &PutPinReq, actor: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(&req.cache)
            || !validate_pin_name(&req.name)
            || !validate_store_path(&req.store_path)
        {
            return Err(BffError::bad_request(
                "invalid cache, pin name, or store path",
            ));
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
        if let Some(pins_path) = &self.pins_json {
            let _guard = self.pins_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut pins = read_pins_json(Some(pins_path));
            pins.insert(
                req.name.clone(),
                RawPinRecord {
                    store_path: req.store_path.clone(),
                    updated: utc_now_rfc3339(),
                    source: "api".to_owned(),
                },
            );
            let _ = write_pins_json_atomic(pins_path, &pins);
        }
        if let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
        {
            let _ = conn.execute(
                "INSERT INTO pins(cache, name, store_path, source, updated_at, updated_by)
                 VALUES (?1, ?2, ?3, 'api', datetime('now'), ?4)
                 ON CONFLICT(cache, name) DO UPDATE SET
                   store_path = excluded.store_path,
                   updated_at = excluded.updated_at,
                   updated_by = excluded.updated_by",
                params![req.cache, req.name, req.store_path, actor],
            );
        }
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("pin '{}/{}' saved", req.cache, req.name),
            redirect: None,
        })
    }

    pub async fn delete_pin(&self, cache: &str, name: &str) -> BffResult<ActionResult> {
        if !validate_cache_name(cache) || !validate_pin_name(name) {
            return Err(BffError::bad_request("invalid cache or pin name"));
        }
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/{}/-/pins/{}",
            self.base_url,
            encode_segment(cache),
            encode_segment(name)
        );
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        if let Some(pins_path) = &self.pins_json {
            let _guard = self.pins_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut pins = read_pins_json(Some(pins_path));
            if pins.remove(name).is_some() {
                let _ = write_pins_json_atomic(pins_path, &pins);
            }
        }
        if let Some(db) = &self.pins_db
            && let Ok(conn) = db.lock()
        {
            let _ = conn.execute(
                "DELETE FROM pins WHERE cache = ?1 AND name = ?2",
                params![cache, name],
            );
        }
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("pin '{cache}/{name}' deleted"),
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

    pub async fn list_tokens(&self) -> BffResult<Vec<IssuedToken>> {
        if let Some(db_path) = &self.server_db
            && db_path.is_file()
        {
            return read_bank_tokens(db_path)
                .map_err(|e| BffError::internal(format!("bank token ledger read failed: {e}")));
        }
        let stdout = self.run_bank_admin(&["token", "list", "--json"]).await?;
        let arr: Vec<serde_json::Value> = serde_json::from_str(&stdout).unwrap_or_default();
        Ok(arr
            .into_iter()
            .map(|t| IssuedToken {
                id: t
                    .get("jti")
                    .or_else(|| t.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                cache: t
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("*")
                    .to_owned(),
                sub: t
                    .get("subject")
                    .or_else(|| t.get("sub"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                access: "token".to_owned(),
                validity: String::new(),
                created_at: t
                    .get("created_at")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                expires_at: t
                    .get("expires_at")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                revoked: t.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false),
            })
            .collect())
    }

    pub async fn create_token(&self, req: &CreateBankTokenReq) -> BffResult<CreatedBankToken> {
        let label = format!("{}:{}", req.cache, req.access);
        let mut args = vec![
            "token",
            "create",
            "--sub",
            req.sub.as_str(),
            "--name",
            label.as_str(),
            "--validity",
            req.validity.as_str(),
            "--read",
            req.cache.as_str(),
            "--json",
        ];
        if req.access.eq_ignore_ascii_case("push") || req.access.eq_ignore_ascii_case("admin") {
            args.push("--write");
            args.push(req.cache.as_str());
        }
        if req.access.eq_ignore_ascii_case("admin") {
            args.push("--admin");
        }
        let stdout = self.run_bank_admin(&args).await?;
        let val: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|e| BffError::upstream(format!("invalid bank admin JSON: {e}")))?;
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
            access: req.access.clone(),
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

    pub async fn trigger_gc(&self) -> BffResult<ActionResult> {
        let _ = self.run_bank_admin(&["gc"]).await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: "garbage collection completed".to_owned(),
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
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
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
                unpinned_count: if pruned { count.max(0) as u64 } else { 0 },
                newest_push: row.get::<_, Option<String>>(4).ok().flatten(),
                pruned,
            })
        })
    {
        for r in rows.flatten() {
            caches.push(r);
        }
    }

    let mut storage = CacheStorageOverview {
        gc_last: "not run since startup".to_owned(),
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

/// Reads store paths for a cache directly from `bank`'s read-only SQLite DB.
pub fn read_bank_paths(db_path: &Path, cache: &str) -> anyhow::Result<Vec<StorePathItem>> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut out = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT o.store_path, COALESCE(n.nar_size, 0), COALESCE(o.created_at, ''), COALESCE(o.system, '')
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.name = ?1 AND c.deleted_at IS NULL
         ORDER BY o.created_at DESC",
    )?;
    let rows = stmt.query_map(params![cache], |row| {
        let sp: String = row.get(0)?;
        let (hash, name) = split_store_path(&sp);
        let nar_size: i64 = row.get(1).unwrap_or(0);
        Ok(StorePathItem {
            store_path: sp,
            hash,
            name,
            nar_size_bytes: nar_size.max(0) as u64,
            created_at: row.get::<_, String>(2).unwrap_or_default(),
            state: None,
            held_by_pins: Vec::new(),
            system: row.get::<_, String>(3).unwrap_or_default(),
        })
    })?;
    for r in rows.flatten() {
        out.push(r);
    }
    Ok(out)
}

/// Reads the token ledger directly from `bank`'s read-only SQLite DB.
pub fn read_bank_tokens(db_path: &Path) -> anyhow::Result<Vec<IssuedToken>> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut out = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT jti, name, subject, expires_at, revoked, created_at
         FROM token
         ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        let name: String = row.get(1).unwrap_or_default();
        let (cache, access) = name
            .split_once(':')
            .map(|(c, a)| (c.to_owned(), a.to_owned()))
            .unwrap_or_else(|| ("*".to_owned(), "token".to_owned()));
        Ok(IssuedToken {
            id: row.get(0)?,
            cache,
            sub: row.get(2).unwrap_or_default(),
            access,
            validity: String::new(),
            created_at: row.get::<_, String>(5).unwrap_or_default(),
            expires_at: row.get::<_, Option<String>>(3).ok().flatten(),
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

fn read_public_caches_by_path(
    db_path: Option<&Path>,
) -> anyhow::Result<BTreeMap<String, BTreeSet<String>>> {
    let mut held: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let Some(p) = db_path else {
        return Ok(held);
    };
    if !p.is_file() {
        return Ok(held);
    }
    let conn = Connection::open_with_flags(
        p,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(Duration::from_secs(15));
    let mut stmt = conn.prepare(
        "SELECT c.name, o.store_path
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         WHERE c.deleted_at IS NULL AND c.is_public = 1",
    )?;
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
}

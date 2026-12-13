//! BFF plugin & pooled HTTP client with Host header, SQLite pins migration, tokens, and GC for `bank`.

use crate::protocol::{
    ArtifactEntry, BankOverview, CacheStorageOverview, CacheSummary, CreateBankTokenReq,
    CreateCacheReq, CreatedBankToken, IssuedToken, LfsOverview, OciRepoSummary, PathListResult,
    PathRetentionState, PinEntry, PutPinReq, StorePathItem,
};
use axum::{
    Json, Router,
    extract::{Path as AxumPath, Query, State},
    http::HeaderMap,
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
use rusqlite::{Connection, params};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct BankPluginConfig {
    pub url: String,
    pub host: Option<String>,
    pub token_file: Option<PathBuf>,
    pub pins_db: Option<PathBuf>,
    pub legacy_pins_json: Option<PathBuf>,
}

impl Default for BankPluginConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8081".to_owned(),
            host: None,
            token_file: None,
            pins_db: None,
            legacy_pins_json: None,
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
        cfg.pins_db = env_path("BANK_PINS_DB");
        cfg.legacy_pins_json = env_path("BANK_LEGACY_PINS_JSON");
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
            self.config.pins_db.clone(),
            self.config.legacy_pins_json.clone(),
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
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.overview().await?))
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
    let _ = state.host.require_signed_in(&headers)?;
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

pub struct BankBackend {
    http: reqwest::Client,
    base_url: String,
    host_header: Option<String>,
    token: TokenFileLoader,
    pins_db: Option<Mutex<Connection>>,
    cache: BffCache,
}

impl BankBackend {
    pub fn new(
        http: reqwest::Client,
        base_url: String,
        host_header: Option<String>,
        token: TokenFileLoader,
        pins_db_path: Option<PathBuf>,
        legacy_pins_json: Option<PathBuf>,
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
            pins_db,
            cache,
        }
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
        let caches_val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::GET,
            &format!("{}/_api/v1/cache-config", self.base_url),
            None,
            &hdrs,
        )
        .await
        .unwrap_or_else(|_| serde_json::json!([]));

        let mut caches = Vec::new();
        if let Some(arr) = caches_val
            .as_array()
            .or_else(|| caches_val.get("caches").and_then(|v| v.as_array()))
        {
            for c in arr {
                caches.push(CacheSummary {
                    name: c
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    public_key: c
                        .get("public_key")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    is_public: c
                        .get("is_public")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    path_count: c.get("path_count").and_then(|v| v.as_u64()).unwrap_or(0),
                    total_size_bytes: c
                        .get("total_size_bytes")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    pin_count: c.get("pin_count").and_then(|v| v.as_u64()).unwrap_or(0),
                    unpinned_count: c
                        .get("unpinned_count")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    newest_push: c
                        .get("newest_push")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    pruned: c.get("pruned").and_then(|v| v.as_bool()).unwrap_or(false),
                });
            }
        }

        let pins = self.list_pins(&caches).await;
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
            storage: CacheStorageOverview::default(),
            artifacts,
            oci_repos,
            lfs: LfsOverview {
                enabled: true,
                object_count: 0,
                total_bytes: 0,
            },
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
        let hdrs = self.extra_headers();
        let url = format!(
            "{}/_api/v1/cache-config/{}/paths",
            self.base_url,
            encode_segment(cache)
        );
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs)
                .await
                .unwrap_or_else(|_| serde_json::json!([]));
        let raw_items = val
            .as_array()
            .or_else(|| val.get("items").and_then(|v| v.as_array()))
            .cloned()
            .unwrap_or_default();
        let q = query.unwrap_or("").trim().to_ascii_lowercase();
        let mut items: Vec<StorePathItem> = raw_items
            .into_iter()
            .map(|v| {
                let sp = v
                    .get("store_path")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_owned();
                let (hash, name) = split_store_path(&sp);
                StorePathItem {
                    store_path: sp,
                    hash,
                    name,
                    nar_size_bytes: v
                        .get("nar_size")
                        .or_else(|| v.get("nar_size_bytes"))
                        .and_then(|n| n.as_u64())
                        .unwrap_or(0),
                    created_at: v
                        .get("created_at")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    state: v
                        .get("state")
                        .and_then(|s| serde_json::from_value::<PathRetentionState>(s.clone()).ok()),
                    held_by_pins: Vec::new(),
                    system: v
                        .get("system")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_owned(),
                }
            })
            .filter(|item| {
                (q.is_empty() || item.store_path.to_ascii_lowercase().contains(&q))
                    && state_filter.is_none_or(|sf| {
                        sf == "all"
                            || item
                                .state
                                .map(|st| format!("{st:?}").eq_ignore_ascii_case(sf))
                                .unwrap_or(false)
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
            counts: BTreeMap::new(),
            systems: Vec::new(),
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

    pub async fn list_tokens(&self) -> BffResult<Vec<IssuedToken>> {
        let hdrs = self.extra_headers();
        let url = format!("{}/_api/v1/tokens", self.base_url);
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &hdrs)
                .await
                .unwrap_or_else(|_| serde_json::json!([]));
        let arr = val
            .get("tokens")
            .and_then(|v| v.as_array())
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .map(|t| IssuedToken {
                id: t
                    .get("id")
                    .or_else(|| t.get("jti"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                cache: t
                    .get("cache")
                    .and_then(|v| v.as_str())
                    .unwrap_or("*")
                    .to_owned(),
                sub: t
                    .get("sub")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                access: t
                    .get("access")
                    .and_then(|v| v.as_str())
                    .unwrap_or("pull")
                    .to_owned(),
                validity: t
                    .get("validity")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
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
        let hdrs = self.extra_headers();
        let url = format!("{}/_api/v1/tokens", self.base_url);
        let body = serde_json::json!({
            "cache": req.cache,
            "sub": req.sub,
            "access": req.access,
            "validity": req.validity,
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
        Ok(CreatedBankToken {
            id: val
                .get("id")
                .or_else(|| val.get("jti"))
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
        let hdrs = self.extra_headers();
        let url = format!("{}/_api/v1/tokens/{}", self.base_url, encode_segment(id));
        let _ = send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &hdrs)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("token {id} revoked"),
            redirect: None,
        })
    }

    pub async fn trigger_gc(&self) -> BffResult<ActionResult> {
        let hdrs = self.extra_headers();
        let url = format!("{}/_api/v1/gc", self.base_url);
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &hdrs).await?;
        self.cache.invalidate("bank:overview").await;
        Ok(ActionResult {
            ok: true,
            message: "background garbage collection started".to_owned(),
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

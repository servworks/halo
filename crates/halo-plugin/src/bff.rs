//! BFF plugin SDK: `HaloBffPlugin`, `BffHost`, `HostAuth`, `BffError`, `BffCache`, and `TokenFileLoader`.

use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, ErrorEnvelope, Identity, PluginManifest, ReadyzInfo, SshKeyItem,
    UiError,
};
use moka::future::Cache;
use serde::{Serialize, de::DeserializeOwned};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug)]
pub struct BffError(pub UiError);

impl BffError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self(UiError::bad_request(msg))
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self(UiError::unauthorized(msg))
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self(UiError::forbidden(msg))
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self(UiError::not_found(msg))
    }

    pub fn upstream(msg: impl Into<String>) -> Self {
        Self(UiError::upstream(msg))
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self(UiError::internal(msg))
    }

    /// Parses an upstream JSON error body (`ErrorEnvelope` or `{ error, message }`) cleanly.
    pub fn from_upstream_response(status: StatusCode, body: &str) -> Self {
        let code_num = status.as_u16();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
            if let Some(err_obj) = val.get("error").and_then(|v| v.as_object()) {
                let code = err_obj
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("upstream_error");
                let msg = err_obj
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("upstream request failed");
                let mut ui = UiError::new(code_num, code, msg);
                if let Some(detail) = err_obj.get("detail").and_then(|v| v.as_str()) {
                    ui = ui.with_detail(detail);
                }
                return Self(ui);
            }
            if let Some(msg) = val
                .get("message")
                .or_else(|| val.get("error"))
                .and_then(|v| v.as_str())
            {
                return Self(UiError::new(code_num, "upstream_error", msg));
            }
        }
        let trimmed = body.trim();
        let msg = if trimmed.is_empty() {
            format!("upstream returned HTTP {code_num}")
        } else {
            trimmed.chars().take(240).collect()
        };
        Self(UiError::new(code_num, "upstream_error", msg))
    }
}

impl From<UiError> for BffError {
    fn from(value: UiError) -> Self {
        Self(value)
    }
}

impl From<anyhow::Error> for BffError {
    fn from(value: anyhow::Error) -> Self {
        Self(UiError::internal(format!("{value:#}")))
    }
}

impl IntoResponse for BffError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(ErrorEnvelope { error: self.0 })).into_response()
    }
}

pub type BffResult<T> = Result<T, BffError>;

/// Short-TTL `moka` cache shared across plugins with write-triggered invalidation.
#[derive(Clone)]
pub struct BffCache {
    inner: Cache<String, serde_json::Value>,
}

impl BffCache {
    pub fn new(ttl: Duration, max_capacity: u64) -> Self {
        let inner = Cache::builder()
            .time_to_live(ttl)
            .max_capacity(max_capacity)
            .build();
        Self { inner }
    }

    pub async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let val = self.inner.get(key).await?;
        serde_json::from_value(val).ok()
    }

    pub async fn put_json<T: Serialize>(&self, key: impl Into<String>, value: &T) {
        if let Ok(val) = serde_json::to_value(value) {
            self.inner.insert(key.into(), val).await;
        }
    }

    pub async fn invalidate(&self, key: &str) {
        self.inner.invalidate(key).await;
    }

    pub fn invalidate_all(&self) {
        self.inner.invalidate_all();
    }
}

struct CachedToken {
    mtime: Option<SystemTime>,
    value: Zeroizing<String>,
}

/// Reloads a bearer token file whenever its mtime changes or after an upstream 401.
pub struct TokenFileLoader {
    path: Option<PathBuf>,
    cached: RwLock<Option<CachedToken>>,
}

impl TokenFileLoader {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            cached: RwLock::new(None),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn get(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if let Ok(guard) = self.cached.read()
            && let Some(entry) = guard.as_ref()
            && entry.mtime == mtime
        {
            return Some(entry.value.as_str().to_owned());
        }
        self.reload()
    }

    pub fn reload(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let raw = std::fs::read_to_string(path).ok()?;
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty() {
            return None;
        }
        let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if let Ok(mut guard) = self.cached.write() {
            *guard = Some(CachedToken {
                mtime,
                value: Zeroizing::new(trimmed.clone()),
            });
        }
        Some(trimmed)
    }
}

/// Auth/CSRF/origin validation bridge implemented by `halo-bff` and injected into every plugin.
pub trait HostAuth: Send + Sync + 'static {
    fn resolve_identity(&self, headers: &HeaderMap) -> Identity;
    fn verified_subject(&self, _headers: &HeaderMap, _user: &str) -> Option<String> {
        None
    }
    fn check_same_origin(&self, headers: &HeaderMap) -> BffResult<()>;
    fn verify_csrf(&self, headers: &HeaderMap) -> bool;
}

/// Shared host services injected into every `HaloBffPlugin`.
#[derive(Clone)]
pub struct BffHost {
    pub app_id: String,
    pub mode_is_fixture: bool,
    pub http: reqwest::Client,
    pub cache: BffCache,
    pub auth: Arc<dyn HostAuth>,
}

impl BffHost {
    pub fn identity(&self, headers: &HeaderMap) -> Identity {
        self.auth.resolve_identity(headers)
    }

    pub fn require_signed_in(&self, headers: &HeaderMap) -> BffResult<Identity> {
        let id = self.identity(headers);
        if !id.signed_in() {
            return Err(BffError::unauthorized("authentication required"));
        }
        Ok(id)
    }

    pub fn require_admin(&self, headers: &HeaderMap, plugin_id: &str) -> BffResult<Identity> {
        let id = self.require_signed_in(headers)?;
        if !id.is_admin_for(plugin_id) {
            return Err(BffError::forbidden(format!(
                "admin role required for {plugin_id}"
            )));
        }
        Ok(id)
    }

    pub fn require_mutation(&self, headers: &HeaderMap) -> BffResult<Identity> {
        self.auth.check_same_origin(headers)?;
        let id = self.require_signed_in(headers)?;
        if !self.auth.verify_csrf(headers) {
            return Err(BffError::forbidden("invalid or missing CSRF token"));
        }
        Ok(id)
    }

    pub fn require_admin_mutation(
        &self,
        headers: &HeaderMap,
        plugin_id: &str,
    ) -> BffResult<Identity> {
        self.auth.check_same_origin(headers)?;
        let id = self.require_admin(headers, plugin_id)?;
        if !self.auth.verify_csrf(headers) {
            return Err(BffError::forbidden("invalid or missing CSRF token"));
        }
        Ok(id)
    }
}

/// Trait implemented by every compiled BFF service plugin inside `plugins/<name>/`.
pub trait HaloBffPlugin: Send + Sync + 'static {
    fn id(&self) -> &'static str;
    fn manifest(&self) -> PluginManifest;

    /// Mounts all `/bff/v1/<plugin>/*` routes onto a stateless `axum::Router` using `host`.
    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router>;

    /// Upstream readiness check surfaced in `GET /readyz`.
    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        let name = self.id().to_owned();
        Box::pin(async move { (name, "ok".to_owned()) })
    }

    /// Optional hook for `/bff/v1/ssh-keys` (GET).
    fn list_ssh_keys(&self, _id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        None
    }

    /// Optional hook for `/bff/v1/ssh-keys` (POST).
    fn add_ssh_key(
        &self,
        _id: Identity,
        _req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        None
    }

    /// Optional hook for `/bff/v1/ssh-keys/{id}` (DELETE).
    fn delete_ssh_key(
        &self,
        _id: Identity,
        _key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        None
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn env_str(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

pub fn env_path(key: &str) -> Option<PathBuf> {
    env_str(key).map(PathBuf::from)
}

pub fn env_cred_or_path(env_key: &str, cred_name: &str) -> Option<PathBuf> {
    if let Some(p) = env_path(env_key) {
        return Some(p);
    }
    if let Some(dir) = env_path("CREDENTIALS_DIRECTORY") {
        let candidate = dir.join(cred_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Sends a JSON request with automatic bearer token attachment and 401 token-file reload retry.
pub async fn send_json<T: DeserializeOwned>(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    method: reqwest::Method,
    url: &str,
    body: Option<&serde_json::Value>,
    extra_headers: &[(&str, &str)],
) -> BffResult<T> {
    let text = send_text(http, token, method, url, body, extra_headers).await?;
    if text.trim().is_empty() {
        return serde_json::from_str("null").map_err(|e| BffError::upstream(e.to_string()));
    }
    serde_json::from_str(&text)
        .map_err(|e| BffError::upstream(format!("invalid JSON from {url}: {e}")))
}

/// Sends a request returning response text, reloading the token file once on HTTP 401.
pub async fn send_text(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    method: reqwest::Method,
    url: &str,
    body: Option<&serde_json::Value>,
    extra_headers: &[(&str, &str)],
) -> BffResult<String> {
    for attempt in 0..2 {
        let mut req = http.request(method.clone(), url);
        if let Some(tok) = token.get() {
            req = req.bearer_auth(tok);
        }
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("upstream request to {url} failed: {e}")))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if status == StatusCode::UNAUTHORIZED && attempt == 0 && token.path().is_some() {
            token.reload();
            continue;
        }
        if !status.is_success() {
            return Err(BffError::from_upstream_response(status, &text));
        }
        return Ok(text);
    }
    Err(BffError::unauthorized("upstream rejected credentials"))
}

/// Probing helper for plugin `/readyz` checks.
pub async fn check_readyz(http: &reqwest::Client, url: &str) -> String {
    match http.get(url).timeout(Duration::from_secs(2)).send().await {
        Ok(r) if r.status().is_success() => "ok".to_owned(),
        Ok(r) => format!("http_{}", r.status().as_u16()),
        Err(_) => "unreachable".to_owned(),
    }
}

pub async fn send_json_with_token<T: DeserializeOwned>(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    method: reqwest::Method,
    url: &str,
    body: Option<&serde_json::Value>,
    extra_headers: &[(&str, &str)],
) -> BffResult<T> {
    send_json(http, token, method, url, body, extra_headers).await
}

pub async fn send_text_with_token(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    method: reqwest::Method,
    url: &str,
    body: Option<&serde_json::Value>,
    extra_headers: &[(&str, &str)],
) -> BffResult<String> {
    send_text(http, token, method, url, body, extra_headers).await
}

pub async fn fetch_readyz(http: &reqwest::Client, base_url: &str, service: &str) -> ReadyzInfo {
    let url = format!("{}/readyz", base_url.trim_end_matches('/'));
    match http.get(&url).send().await {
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
                        .unwrap_or(service)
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
                service: service.to_owned(),
                version: String::new(),
                checks: serde_json::json!({}),
            }
        }
        Ok(res) => ReadyzInfo {
            status: format!("http_{}", res.status().as_u16()),
            service: service.to_owned(),
            version: String::new(),
            checks: serde_json::json!({}),
        },
        Err(e) => ReadyzInfo {
            status: "unreachable".to_owned(),
            service: service.to_owned(),
            version: String::new(),
            checks: serde_json::json!({ "error": e.to_string() }),
        },
    }
}

pub async fn proxy_list_ssh_keys(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    extra_headers: &[(&str, &str)],
) -> BffResult<Vec<SshKeyItem>> {
    proxy_list_ssh_keys_with_query(http, token, base_url, None, extra_headers).await
}

pub async fn proxy_list_ssh_keys_with_query(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    query: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> BffResult<Vec<SshKeyItem>> {
    let base = format!("{}/api/v1/auth/ssh-keys", base_url.trim_end_matches('/'));
    let url = match query {
        Some(q) if !q.is_empty() => format!("{base}?{q}"),
        _ => base,
    };
    let val: serde_json::Value =
        send_json(http, token, reqwest::Method::GET, &url, None, extra_headers).await?;
    let arr = val
        .get("keys")
        .or_else(|| val.get("ssh_keys"))
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(SshKeyItem {
            id: item
                .get("id")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default(),
            title: item
                .get("title")
                .or_else(|| item.get("name"))
                .or_else(|| item.get("comment"))
                .and_then(|v| v.as_str())
                .unwrap_or("key")
                .to_owned(),
            fingerprint: item
                .get("fingerprint")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            key_type: item
                .get("key_type")
                .or_else(|| item.get("algorithm"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            public_key: item
                .get("public_key")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            created_at: item.get("created_at").and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            }),
            last_used_at: item.get("last_used_at").and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            }),
        });
    }
    Ok(out)
}

pub async fn proxy_add_ssh_key(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    req: &CreateSshKeyReq,
    extra_headers: &[(&str, &str)],
) -> BffResult<SshKeyItem> {
    let body = serde_json::json!({
        "name": req.title,
        "public_key": req.public_key,
    });
    proxy_add_ssh_key_body(
        http,
        token,
        base_url,
        &req.title,
        &req.public_key,
        &body,
        extra_headers,
    )
    .await
}

pub async fn proxy_add_ssh_key_body(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    title: &str,
    public_key: &str,
    body: &serde_json::Value,
    extra_headers: &[(&str, &str)],
) -> BffResult<SshKeyItem> {
    let url = format!("{}/api/v1/auth/ssh-keys", base_url.trim_end_matches('/'));
    let val: serde_json::Value = send_json(
        http,
        token,
        reqwest::Method::POST,
        &url,
        Some(body),
        extra_headers,
    )
    .await?;
    Ok(SshKeyItem {
        id: val
            .get("id")
            .and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            })
            .unwrap_or_else(|| "new".to_owned()),
        title: title.to_owned(),
        fingerprint: val
            .get("fingerprint")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        key_type: val
            .get("key_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        public_key: Some(public_key.to_owned()),
        created_at: val
            .get("created_at")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        last_used_at: None,
    })
}

pub async fn proxy_delete_ssh_key(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    id: &str,
    extra_headers: &[(&str, &str)],
) -> BffResult<()> {
    let url = format!(
        "{}/api/v1/auth/ssh-keys/{}",
        base_url.trim_end_matches('/'),
        halo_protocol::routes::encode_segment(id)
    );
    let _ = send_text(
        http,
        token,
        reqwest::Method::DELETE,
        &url,
        None,
        extra_headers,
    )
    .await?;
    Ok(())
}

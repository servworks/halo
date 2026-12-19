//! BFF plugin proxying authenticated JSON API calls, multipart uploads, exports, and SSE streams to `desk`.

use axum::{
    Json, Router,
    body::Body,
    extract::{Multipart, OriginalUri, Path, Query, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{
        IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::{any, get},
};
use futures_core::Stream;
use futures_util::StreamExt;
use halo_plugin::bff::{
    BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader, check_readyz,
    env_cred_or_path, env_str, proxy_add_ssh_key_body, proxy_delete_ssh_key,
    proxy_list_ssh_keys_with_query,
};
use halo_protocol::{ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem};
use serde::Deserialize;
use serde_json::Value;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct DeskPluginConfig {
    pub url: String,
    pub host: Option<String>,
    pub token_file: Option<PathBuf>,
    pub proxy_secret_file: Option<PathBuf>,
}

impl Default for DeskPluginConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8070".to_owned(),
            host: None,
            token_file: None,
            proxy_secret_file: None,
        }
    }
}

impl DeskPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(u) = env_str("DESK_URL") {
            cfg.url = u;
        }
        cfg.host = env_str("DESK_HOST");
        cfg.token_file = env_cred_or_path("DESK_TOKEN_FILE", "desk-token");
        cfg.proxy_secret_file = env_cred_or_path("HALO_PROXY_SECRET_FILE", "proxy-secret");
        cfg
    }
}

pub struct DeskPlugin {
    config: DeskPluginConfig,
    http: reqwest::Client,
    token: Arc<TokenFileLoader>,
    proxy_secret: Arc<TokenFileLoader>,
}

impl DeskPlugin {
    pub fn new(config: DeskPluginConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let token = Arc::new(TokenFileLoader::new(config.token_file.clone()));
        let proxy_secret = Arc::new(TokenFileLoader::new(config.proxy_secret_file.clone()));
        Self {
            config,
            http,
            token,
            proxy_secret,
        }
    }

    pub fn from_env() -> Self {
        Self::new(DeskPluginConfig::from_env())
    }
}

#[derive(Clone)]
struct DeskRouteState {
    host: Arc<BffHost>,
    base_url: String,
    host_header: Option<String>,
    token: Arc<TokenFileLoader>,
    proxy_secret: Arc<TokenFileLoader>,
}

fn build_identity_headers(
    id: &Identity,
    host_header: Option<&str>,
    proxy_secret: &TokenFileLoader,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(h) = host_header {
        out.push(("Host".to_owned(), h.to_owned()));
    }
    if let Some(sec) = proxy_secret.get() {
        out.push(("X-Proxy-Secret".to_owned(), sec));
    }
    if let Some(user) = id.user.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.push(("X-Forwarded-Preferred-Username".to_owned(), user.to_owned()));
        if !id.roles.is_empty() {
            let groups: Vec<&str> = id.roles.iter().map(String::as_str).collect();
            out.push(("X-Forwarded-Groups".to_owned(), groups.join(",")));
        }
    }
    out
}

impl HaloBffPlugin for DeskPlugin {
    fn id(&self) -> &'static str {
        "desk"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let state = DeskRouteState {
            host,
            base_url: self.config.url.clone(),
            host_header: self.config.host.clone(),
            token: self.token.clone(),
            proxy_secret: self.proxy_secret.clone(),
        };

        let r = Router::new()
            .route("/bff/v1/desk/events", get(proxy_events))
            .route(
                "/bff/v1/desk/tickets/{key}/attachments",
                get(proxy_list_attachments).post(proxy_upload_attachment),
            )
            .route(
                "/bff/v1/desk/tickets/{key}/attachments/{id}",
                get(proxy_download_attachment).delete(proxy_delete_attachment),
            )
            .route("/bff/v1/desk/projects/{key}/export", get(proxy_export))
            .route("/bff/v1/desk/{*rest}", any(proxy_api_any))
            .with_state(state);

        Ok(r)
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        let http = self.http.clone();
        let url = format!("{}/readyz", self.config.url.trim_end_matches('/'));
        Box::pin(async move { ("desk".to_owned(), check_readyz(&http, &url).await) })
    }

    fn list_ssh_keys(&self, id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        let http = self.http.clone();
        let base_url = self.config.url.clone();
        let host = self.config.host.clone();
        let proxy_secret = self.proxy_secret.clone();
        Some(Box::pin(async move {
            let hdrs = build_identity_headers(&id, host.as_deref(), &proxy_secret);
            let refs: Vec<(&str, &str)> =
                hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let loader = TokenFileLoader::new(None);
            proxy_list_ssh_keys_with_query(&http, &loader, &base_url, None, &refs).await
        }))
    }

    fn add_ssh_key(
        &self,
        id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        let http = self.http.clone();
        let base_url = self.config.url.clone();
        let host = self.config.host.clone();
        let proxy_secret = self.proxy_secret.clone();
        Some(Box::pin(async move {
            let hdrs = build_identity_headers(&id, host.as_deref(), &proxy_secret);
            let refs: Vec<(&str, &str)> =
                hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let loader = TokenFileLoader::new(None);
            let body = serde_json::json!({ "name": req.title, "public_key": req.public_key });
            proxy_add_ssh_key_body(
                &http,
                &loader,
                &base_url,
                &req.title,
                &req.public_key,
                &body,
                &refs,
            )
            .await
        }))
    }

    fn delete_ssh_key(
        &self,
        id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        let http = self.http.clone();
        let base_url = self.config.url.clone();
        let host = self.config.host.clone();
        let proxy_secret = self.proxy_secret.clone();
        Some(Box::pin(async move {
            let hdrs = build_identity_headers(&id, host.as_deref(), &proxy_secret);
            let refs: Vec<(&str, &str)> =
                hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let loader = TokenFileLoader::new(None);
            proxy_delete_ssh_key(&http, &loader, &base_url, &key_id, &refs).await?;
            Ok(ActionResult {
                ok: true,
                message: format!("Revoked SSH key {key_id}"),
                redirect: None,
            })
        }))
    }
}

#[derive(Deserialize)]
struct EventsQuery {
    #[serde(default)]
    project: Option<String>,
}

async fn proxy_events(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Query(q): Query<EventsQuery>,
) -> BffResult<Sse<impl Stream<Item = Result<SseEvent, Infallible>>>> {
    let id = st.host.require_signed_in(&headers)?;
    let base = st.base_url.trim_end_matches('/');
    let url = match q.project.as_deref().filter(|s| !s.is_empty()) {
        Some(p) => format!("{base}/api/v1/events?project={p}"),
        None => format!("{base}/api/v1/events"),
    };
    let extra = build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| BffError::internal(e.to_string()))?;
    let mut req = client.get(&url);
    for (k, v) in extra {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(format!("desk SSE failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(BffError::upstream(format!(
            "desk SSE returned HTTP {}",
            resp.status()
        )));
    }
    let byte_stream = resp.bytes_stream();
    let event_stream = byte_stream.filter_map(|chunk| async move {
        let bytes = chunk.ok()?;
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            if let Some(data) = line.strip_prefix("data:") {
                return Some(Ok(SseEvent::default().event("desk").data(data.trim())));
            }
        }
        None
    });
    Ok(Sse::new(event_stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20))))
}

async fn proxy_api_any(
    State(st): State<DeskRouteState>,
    method: Method,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Path(rest): Path<String>,
    body: bytes::Bytes,
) -> BffResult<impl IntoResponse> {
    if rest.contains("..") || rest.starts_with('/') {
        return Err(BffError::bad_request("invalid API path"));
    }
    let is_public_intake = rest.starts_with("intake/");
    let id = if method == Method::GET || method == Method::HEAD {
        if is_public_intake {
            st.host.identity(&headers)
        } else {
            st.host.require_signed_in(&headers)?
        }
    } else if is_public_intake {
        st.host.identity(&headers)
    } else {
        st.host.require_mutation(&headers)?
    };

    let base = st.base_url.trim_end_matches('/');
    let url = match uri.query().filter(|q| !q.is_empty()) {
        Some(q) => format!("{base}/api/v1/{rest}?{q}"),
        None => format!("{base}/api/v1/{rest}"),
    };
    let req_method = reqwest::Method::from_bytes(method.as_str().as_bytes())
        .map_err(|_| BffError::bad_request("unsupported HTTP method"))?;
    let extra = build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret);
    let mut req = st.host.http.request(req_method, &url);
    if let Some(tok) = st.token.get()
        && !id.signed_in()
        && !is_public_intake
    {
        req = req.bearer_auth(tok);
    }
    for (k, v) in extra {
        req = req.header(k, v);
    }
    if !body.is_empty() {
        req = req
            .header(header::CONTENT_TYPE, "application/json")
            .body(body);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(format!("desk request failed: {e}")))?;
    let status =
        StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(BffError::from_upstream_response(status, &text));
    }
    let val: Value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text)
            .map_err(|e| BffError::upstream(format!("invalid desk JSON: {e}")))?
    };
    Ok((status, Json(val)))
}

async fn proxy_list_attachments(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> BffResult<impl IntoResponse> {
    let id = st.host.require_signed_in(&headers)?;
    let url = format!(
        "{}/api/v1/tickets/{key}/attachments",
        st.base_url.trim_end_matches('/')
    );
    let mut req = st.host.http.get(&url);
    for (k, v) in build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret) {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(e.to_string()))?;
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(BffError::from_upstream_response(status, &text));
    }
    let val: Value = serde_json::from_str(&text).unwrap_or(Value::Array(vec![]));
    Ok((status, Json(val)))
}

async fn proxy_upload_attachment(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Path(key): Path<String>,
    mut multipart: Multipart,
) -> BffResult<impl IntoResponse> {
    let id = st.host.require_mutation(&headers)?;
    let mut form = reqwest::multipart::Form::new();
    let mut got_file = false;
    if let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| BffError::bad_request(format!("multipart error: {e}")))?
    {
        let fname = field.file_name().unwrap_or("attachment.bin").to_owned();
        let ct = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_owned();
        let bytes = field
            .bytes()
            .await
            .map_err(|e| BffError::bad_request(format!("reading upload: {e}")))?;
        let part = reqwest::multipart::Part::bytes(bytes.to_vec())
            .file_name(fname)
            .mime_str(&ct)
            .map_err(|e| BffError::bad_request(e.to_string()))?;
        form = form.part("file", part);
        got_file = true;
    }
    if !got_file {
        return Err(BffError::bad_request("missing file field"));
    }
    let url = format!(
        "{}/api/v1/tickets/{key}/attachments",
        st.base_url.trim_end_matches('/')
    );
    let mut req = st.host.http.post(&url).multipart(form);
    for (k, v) in build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret) {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(format!("upload failed: {e}")))?;
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::CREATED);
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(BffError::from_upstream_response(status, &text));
    }
    let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok((status, Json(val)))
}

async fn proxy_download_attachment(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Path((key, att_id)): Path<(String, String)>,
) -> BffResult<Response> {
    let id = st.host.require_signed_in(&headers)?;
    let url = format!(
        "{}/api/v1/tickets/{key}/attachments/{att_id}",
        st.base_url.trim_end_matches('/')
    );
    let mut req = st.host.http.get(&url);
    for (k, v) in build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret) {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(format!("attachment fetch failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(BffError::not_found("attachment not found"));
    }
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let cd = resp
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| BffError::upstream(e.to_string()))?;
    let mut out = Response::new(Body::from(bytes));
    if let Ok(hv) = HeaderValue::from_str(&ct) {
        out.headers_mut().insert(header::CONTENT_TYPE, hv);
    }
    if let Some(cd_str) = cd
        && let Ok(hv) = HeaderValue::from_str(&cd_str)
    {
        out.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
    }
    Ok(out)
}

async fn proxy_delete_attachment(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Path((key, att_id)): Path<(String, String)>,
) -> BffResult<impl IntoResponse> {
    let id = st.host.require_mutation(&headers)?;
    let url = format!(
        "{}/api/v1/tickets/{key}/attachments/{att_id}",
        st.base_url.trim_end_matches('/')
    );
    let mut req = st.host.http.delete(&url);
    for (k, v) in build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret) {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(e.to_string()))?;
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(BffError::from_upstream_response(status, &text));
    }
    let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok((status, Json(val)))
}

async fn proxy_export(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Path(key): Path<String>,
) -> BffResult<Response> {
    let id = st.host.require_signed_in(&headers)?;
    let base = st.base_url.trim_end_matches('/');
    let url = match uri.query().filter(|q| !q.is_empty()) {
        Some(q) => format!("{base}/api/v1/projects/{key}/export?{q}"),
        None => format!("{base}/api/v1/projects/{key}/export"),
    };
    let mut req = st.host.http.get(&url);
    for (k, v) in build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret) {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(e.to_string()))?;
    if !resp.status().is_success() {
        let code = StatusCode::from_u16(resp.status().as_u16())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let text = resp.text().await.unwrap_or_default();
        return Err(BffError::from_upstream_response(code, &text));
    }
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_owned();
    let cd = resp
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| BffError::upstream(e.to_string()))?;
    let mut out = Response::new(Body::from(bytes));
    if let Ok(hv) = HeaderValue::from_str(&ct) {
        out.headers_mut().insert(header::CONTENT_TYPE, hv);
    }
    if let Some(cd_str) = cd
        && let Ok(hv) = HeaderValue::from_str(&cd_str)
    {
        out.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
    }
    Ok(out)
}

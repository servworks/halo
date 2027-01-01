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
use std::collections::VecDeque;
use std::convert::Infallible;
use std::path::{Path as FsPath, PathBuf};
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
    sse_http: reqwest::Client,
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
        let sse_http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let token = Arc::new(TokenFileLoader::new(config.token_file.clone()));
        let proxy_secret = Arc::new(TokenFileLoader::new(config.proxy_secret_file.clone()));
        Self {
            config,
            http,
            sse_http,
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
    sse_http: reqwest::Client,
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
            sse_http: self.sse_http.clone(),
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
            .route(
                "/bff/v1/desk/plans/{key}/artifacts",
                get(proxy_list_plan_artifacts).post(proxy_upload_plan_artifact),
            )
            .route(
                "/bff/v1/desk/artifacts/{id}/download",
                get(proxy_download_artifact_by_id),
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
        let token = self.token.clone();
        let proxy_secret = self.proxy_secret.clone();
        Some(Box::pin(async move {
            let hdrs = build_identity_headers(&id, host.as_deref(), &proxy_secret);
            let refs: Vec<(&str, &str)> =
                hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            proxy_list_ssh_keys_with_query(&http, &token, &base_url, None, &refs).await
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
        let token = self.token.clone();
        let proxy_secret = self.proxy_secret.clone();
        Some(Box::pin(async move {
            let hdrs = build_identity_headers(&id, host.as_deref(), &proxy_secret);
            let refs: Vec<(&str, &str)> =
                hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let body = serde_json::json!({ "name": req.title, "public_key": req.public_key });
            proxy_add_ssh_key_body(
                &http,
                &token,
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
        let token = self.token.clone();
        let proxy_secret = self.proxy_secret.clone();
        Some(Box::pin(async move {
            let hdrs = build_identity_headers(&id, host.as_deref(), &proxy_secret);
            let refs: Vec<(&str, &str)> =
                hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            proxy_delete_ssh_key(&http, &token, &base_url, &key_id, &refs).await?;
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
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    events: Option<String>,
    #[serde(default)]
    actor: Option<String>,
    #[serde(default)]
    exclude_self: Option<bool>,
    #[serde(default)]
    mine: Option<bool>,
}

fn find_sse_delimiter(buf: &[u8]) -> Option<(usize, usize)> {
    for i in 0..buf.len() {
        if buf[i] == b'\n' {
            if buf.get(i + 1) == Some(&b'\n') {
                return Some((i, 2));
            }
            if buf.get(i + 1) == Some(&b'\r') && buf.get(i + 2) == Some(&b'\n') {
                return Some((i, 3));
            }
        } else if buf[i] == b'\r' && buf.get(i + 1) == Some(&b'\n') {
            if buf.get(i + 2) == Some(&b'\r') && buf.get(i + 3) == Some(&b'\n') {
                return Some((i, 4));
            }
            if buf.get(i + 2) == Some(&b'\n') {
                return Some((i, 3));
            }
        }
    }
    None
}

fn parse_sse_data(frame: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(frame);
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix("data:") {
            lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn drain_sse_frames(buf: &mut Vec<u8>, out: &mut VecDeque<String>) {
    while let Some((pos, delim_len)) = find_sse_delimiter(buf) {
        let frame = buf[..pos].to_vec();
        buf.drain(..pos + delim_len);
        if let Some(data) = parse_sse_data(&frame) {
            out.push_back(data);
        }
    }
    if buf.len() > 1024 * 1024 {
        buf.clear();
    }
}

fn infer_mime_from_filename(filename: &str) -> &'static str {
    let ext = FsPath::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("md" | "markdown") => "text/markdown; charset=utf-8",
        Some("json") => "application/json",
        Some("yaml" | "yml") => "text/yaml; charset=utf-8",
        Some("diff" | "patch") => "text/x-diff; charset=utf-8",
        Some("toml" | "txt" | "log") => "text/plain; charset=utf-8",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn resolve_upload_mime(content_type: Option<&str>, filename: &str) -> String {
    if let Some(ct) = content_type.map(str::trim).filter(|s| !s.is_empty()) {
        let essence = ct.split(';').next().unwrap_or("").trim();
        if !essence.eq_ignore_ascii_case("application/octet-stream") {
            return ct.to_owned();
        }
    }
    infer_mime_from_filename(filename).to_owned()
}

async fn proxy_events(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Query(q): Query<EventsQuery>,
) -> BffResult<Sse<impl Stream<Item = Result<SseEvent, Infallible>>>> {
    let id = st.host.require_signed_in(&headers)?;
    let base = st.base_url.trim_end_matches('/');
    let mut params: Vec<(&str, String)> = Vec::new();
    if let Some(p) = q.project.as_deref().filter(|s| !s.is_empty()) {
        params.push(("project", p.to_owned()));
    }
    if let Some(t) = q.ticket.as_deref().filter(|s| !s.is_empty()) {
        params.push(("ticket", t.to_owned()));
    }
    if let Some(ev) = q.events.as_deref().filter(|s| !s.is_empty()) {
        params.push(("events", ev.to_owned()));
    }
    if let Some(a) = q.actor.as_deref().filter(|s| !s.is_empty()) {
        params.push(("actor", a.to_owned()));
    }
    if let Some(es) = q.exclude_self {
        params.push(("exclude_self", es.to_string()));
    }
    if let Some(m) = q.mine {
        params.push(("mine", m.to_string()));
    }
    let url = if params.is_empty() {
        format!("{base}/api/v1/events")
    } else {
        let qs: String = params
            .iter()
            .map(|(k, v)| {
                let enc: String = v
                    .bytes()
                    .flat_map(|b| {
                        if b.is_ascii_alphanumeric()
                            || matches!(b, b'-' | b'_' | b'.' | b',' | b':')
                        {
                            vec![b as char]
                        } else {
                            format!("%{b:02X}").chars().collect()
                        }
                    })
                    .collect();
                format!("{k}={enc}")
            })
            .collect::<Vec<_>>()
            .join("&");
        format!("{base}/api/v1/events?{qs}")
    };
    let extra = build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret);
    let mut req = st.sse_http.get(&url);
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
    let byte_stream = Box::pin(resp.bytes_stream());
    let event_stream = futures_util::stream::unfold(
        (byte_stream, Vec::<u8>::new(), VecDeque::<String>::new()),
        |(mut bytes_stream, mut buf, mut pending)| async move {
            loop {
                if let Some(data) = pending.pop_front() {
                    return Some((
                        Ok(SseEvent::default().event("desk").data(data)),
                        (bytes_stream, buf, pending),
                    ));
                }
                let chunk = match bytes_stream.next().await {
                    Some(Ok(c)) => c,
                    Some(Err(_)) | None => return None,
                };
                buf.extend_from_slice(&chunk);
                drain_sse_frames(&mut buf, &mut pending);
            }
        },
    );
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

fn build_upstream_url(base_url: &str, path: &str, uri: &axum::http::Uri) -> String {
    let base = base_url.trim_end_matches('/');
    match uri.query().filter(|q| !q.is_empty()) {
        Some(q) => format!("{base}{path}?{q}"),
        None => format!("{base}{path}"),
    }
}

async fn proxy_list_json_array(
    st: &DeskRouteState,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
    target_path: &str,
) -> BffResult<(StatusCode, Json<Value>)> {
    let id = st.host.require_signed_in(headers)?;
    let url = build_upstream_url(&st.base_url, target_path, uri);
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

async fn proxy_list_attachments(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Path(key): Path<String>,
) -> BffResult<impl IntoResponse> {
    proxy_list_json_array(
        &st,
        &headers,
        &uri,
        &format!("/api/v1/tickets/{key}/attachments"),
    )
    .await
}

async fn proxy_list_plan_artifacts(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Path(key): Path<String>,
) -> BffResult<impl IntoResponse> {
    proxy_list_json_array(
        &st,
        &headers,
        &uri,
        &format!("/api/v1/plans/{key}/artifacts"),
    )
    .await
}

/// Forwards all multipart fields and query parameters to an upstream artifact upload route.
async fn proxy_multipart_upload(
    st: &DeskRouteState,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
    target_path: &str,
    mut multipart: Multipart,
) -> BffResult<(StatusCode, Json<Value>)> {
    let id = st.host.require_mutation(headers)?;
    let mut form = reqwest::multipart::Form::new();
    let mut got_file = false;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| BffError::bad_request(format!("multipart error: {e}")))?
    {
        let name = field.name().unwrap_or("file").to_owned();
        let fname = field.file_name().map(ToOwned::to_owned);
        let ct = field.content_type().map(ToOwned::to_owned);
        if fname.is_some() || name == "file" {
            let file_name = fname.unwrap_or_else(|| "attachment.bin".to_owned());
            let mime = resolve_upload_mime(ct.as_deref(), &file_name);
            let bytes = field
                .bytes()
                .await
                .map_err(|e| BffError::bad_request(format!("reading upload: {e}")))?;
            let part = reqwest::multipart::Part::bytes(bytes.to_vec())
                .file_name(file_name)
                .mime_str(&mime)
                .map_err(|e| BffError::bad_request(e.to_string()))?;
            form = form.part(name, part);
            got_file = true;
        } else {
            let text = field
                .text()
                .await
                .map_err(|e| BffError::bad_request(format!("reading field {name}: {e}")))?;
            form = form.text(name, text);
        }
    }
    if !got_file {
        return Err(BffError::bad_request("missing file field"));
    }
    let url = build_upstream_url(&st.base_url, target_path, uri);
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

async fn proxy_upload_attachment(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Path(key): Path<String>,
    multipart: Multipart,
) -> BffResult<impl IntoResponse> {
    proxy_multipart_upload(
        &st,
        &headers,
        &uri,
        &format!("/api/v1/tickets/{key}/attachments"),
        multipart,
    )
    .await
}

async fn proxy_upload_plan_artifact(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Path(key): Path<String>,
    multipart: Multipart,
) -> BffResult<impl IntoResponse> {
    proxy_multipart_upload(
        &st,
        &headers,
        &uri,
        &format!("/api/v1/plans/{key}/artifacts"),
        multipart,
    )
    .await
}

/// Streams an active artifact blob or passes through a 410 Gone JSON tombstone verbatim.
async fn proxy_artifact_download(
    st: &DeskRouteState,
    headers: &HeaderMap,
    target_path: &str,
) -> BffResult<Response> {
    let id = st.host.require_signed_in(headers)?;
    let url = format!("{}{target_path}", st.base_url.trim_end_matches('/'));
    let mut req = st.host.http.get(&url);
    for (k, v) in build_identity_headers(&id, st.host_header.as_deref(), &st.proxy_secret) {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| BffError::upstream(format!("attachment fetch failed: {e}")))?;
    let status =
        StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    if status == StatusCode::GONE {
        let text = resp.text().await.unwrap_or_default();
        let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| {
            serde_json::json!({
                "code": "expired",
                "status": "expired",
            })
        });
        return Ok((StatusCode::GONE, Json(val)).into_response());
    }
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(BffError::from_upstream_response(status, &text));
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

async fn proxy_download_attachment(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Path((key, att_id)): Path<(String, String)>,
) -> BffResult<Response> {
    proxy_artifact_download(
        &st,
        &headers,
        &format!("/api/v1/tickets/{key}/attachments/{att_id}"),
    )
    .await
}

async fn proxy_download_artifact_by_id(
    State(st): State<DeskRouteState>,
    headers: HeaderMap,
    Path(att_id): Path<String>,
) -> BffResult<Response> {
    proxy_artifact_download(
        &st,
        &headers,
        &format!("/api/v1/artifacts/{att_id}/download"),
    )
    .await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_and_infers_upload_mime_types() {
        assert_eq!(resolve_upload_mime(None, "shot.PNG"), "image/png");
        assert_eq!(
            resolve_upload_mime(Some("application/octet-stream"), "photo.jpeg"),
            "image/jpeg"
        );
        assert_eq!(resolve_upload_mime(None, "anim.gif"), "image/gif");
        assert_eq!(resolve_upload_mime(None, "hero.webp"), "image/webp");
        assert_eq!(resolve_upload_mime(None, "diagram.svg"), "image/svg+xml");
        assert_eq!(
            resolve_upload_mime(None, "walkthrough.md"),
            "text/markdown; charset=utf-8"
        );
        assert_eq!(resolve_upload_mime(None, "report.json"), "application/json");
        assert_eq!(
            resolve_upload_mime(None, "plan.toml"),
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            resolve_upload_mime(None, "config.yml"),
            "text/yaml; charset=utf-8"
        );
        assert_eq!(
            resolve_upload_mime(None, "changes.diff"),
            "text/x-diff; charset=utf-8"
        );
        assert_eq!(resolve_upload_mime(None, "spec.pdf"), "application/pdf");
        assert_eq!(
            resolve_upload_mime(None, "blob.bin"),
            "application/octet-stream"
        );
        assert_eq!(
            resolve_upload_mime(Some("image/avif"), "pic.bin"),
            "image/avif"
        );

        for name in [
            "a.png", "a.jpg", "a.gif", "a.webp", "a.svg", "a.md", "a.json", "a.yaml", "a.diff",
            "a.toml", "a.pdf", "a.bin",
        ] {
            let mime = resolve_upload_mime(None, name);
            assert!(
                reqwest::multipart::Part::bytes(vec![])
                    .mime_str(&mime)
                    .is_ok(),
                "invalid mime {mime} for {name}"
            );
        }
    }

    #[test]
    fn drains_coalesced_and_split_sse_frames() {
        let mut buf = Vec::new();
        let mut out = VecDeque::new();

        buf.extend_from_slice(
            b"event: plan.applied\ndata: {\"k\":\"P-1\"}\n\nevent: ticket.claimed\ndata: {\"k\":\"P-2\"}\r\n\r\n: keepalive\n\nevent: partial\ndata: {\"k\":",
        );
        drain_sse_frames(&mut buf, &mut out);
        assert_eq!(out.pop_front().as_deref(), Some("{\"k\":\"P-1\"}"));
        assert_eq!(out.pop_front().as_deref(), Some("{\"k\":\"P-2\"}"));
        assert!(out.is_empty());

        buf.extend_from_slice(b"\"P-3\"}\n\n");
        drain_sse_frames(&mut buf, &mut out);
        assert_eq!(out.pop_front().as_deref(), Some("{\"k\":\"P-3\"}"));
        assert!(out.is_empty());
        assert!(buf.is_empty());
    }
}

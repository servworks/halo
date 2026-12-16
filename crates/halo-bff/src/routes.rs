//! Core generic `/bff/v1/*` routes: session, plugin discovery, SSH key delegation, and external proxy.

use crate::AppState;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, RawQuery, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{any, delete, get},
};
use halo_plugin::bff::{BffError, BffResult};
use halo_protocol::{ActionResult, CreateSshKeyReq, PluginsListResponse, SessionInfo, SshKeyItem};
use std::sync::Arc;

pub fn core_bff_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/bff/v1/session", get(get_session))
        .route("/bff/v1/plugins", get(list_plugins))
        .route("/bff/v1/ssh-keys", get(list_ssh_keys).post(add_ssh_key))
        .route("/bff/v1/ssh-keys/{id}", delete(delete_ssh_key))
        .route("/bff/v1/ext/{plugin_id}", any(proxy_external_root))
        .route("/bff/v1/ext/{plugin_id}/{*path}", any(proxy_external_path))
}

async fn get_session(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let identity = state.host.identity(&headers);
    let is_admin = identity.is_admin_for(&state.config.app);
    let prefix = state
        .oidc
        .as_deref()
        .map(|o| o.prefix())
        .unwrap_or("/oauth2");
    let (csrf_token, set_cookie) = state
        .csrf
        .token_and_cookie(&headers, identity.user.as_deref());
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(cookie) = set_cookie
        && let Ok(val) = HeaderValue::from_str(&cookie)
    {
        resp_headers.insert(header::SET_COOKIE, val);
    }
    let body = SessionInfo {
        app: state.config.app.clone(),
        identity,
        is_admin,
        csrf_token,
        login_url: format!("{prefix}/start?rd=/"),
        sign_out_url: format!(
            "{prefix}/sign_out?rd=https%3A%2F%2Fgate.bresilla.com%2Fauth%2Flogout"
        ),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    (StatusCode::OK, resp_headers, Json(body)).into_response()
}

async fn list_plugins(State(state): State<Arc<AppState>>) -> Json<PluginsListResponse> {
    let mut plugins = Vec::new();
    if let Some(active) = state.registry.get(&state.config.app) {
        plugins.push(active.manifest());
    }
    plugins.extend(state.external.manifests());
    Json(PluginsListResponse {
        active: state.config.app.clone(),
        plugins,
    })
}

async fn list_ssh_keys(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<SshKeyItem>>> {
    let id = state.host.require_signed_in(&headers)?;
    let Some(plugin) = state.registry.get(&state.config.app) else {
        return Ok(Json(Vec::new()));
    };
    let Some(fut) = plugin.list_ssh_keys(id) else {
        return Ok(Json(Vec::new()));
    };
    Ok(Json(fut.await?))
}

async fn add_ssh_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateSshKeyReq>,
) -> BffResult<Json<SshKeyItem>> {
    let id = state.host.require_mutation(&headers)?;
    let plugin = state
        .registry
        .get(&state.config.app)
        .ok_or_else(|| BffError::bad_request("SSH key management not supported by this plugin"))?;
    let fut = plugin
        .add_ssh_key(id, req)
        .ok_or_else(|| BffError::bad_request("SSH key management not supported by this plugin"))?;
    Ok(Json(fut.await?))
}

async fn delete_ssh_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    let plugin = state
        .registry
        .get(&state.config.app)
        .ok_or_else(|| BffError::bad_request("SSH key management not supported by this plugin"))?;
    let fut = plugin
        .delete_ssh_key(id, key_id)
        .ok_or_else(|| BffError::bad_request("SSH key management not supported by this plugin"))?;
    Ok(Json(fut.await?))
}

async fn proxy_external_root(
    State(state): State<Arc<AppState>>,
    Path(plugin_id): Path<String>,
    RawQuery(query): RawQuery,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> BffResult<Response> {
    let target = match query {
        Some(q) if !q.is_empty() => format!("?{q}"),
        _ => String::new(),
    };
    state
        .external
        .proxy_request(&state.host, &plugin_id, &target, method, &headers, body)
        .await
}

async fn proxy_external_path(
    State(state): State<Arc<AppState>>,
    Path((plugin_id, rel_path)): Path<(String, String)>,
    RawQuery(query): RawQuery,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> BffResult<Response> {
    let target = match query {
        Some(q) if !q.is_empty() => format!("{rel_path}?{q}"),
        _ => rel_path,
    };
    state
        .external
        .proxy_request(&state.host, &plugin_id, &target, method, &headers, body)
        .await
}

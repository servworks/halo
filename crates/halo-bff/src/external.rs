//! External HTTP / Unix-domain-socket plugin discovery, management, and authenticated BFF proxy.

use anyhow::{Context, bail};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use halo_plugin::bff::{BffError, BffHost, BffResult, TokenFileLoader, check_readyz};
use halo_protocol::{
    ExternalPluginDiscovery, Identity, PluginKind, PluginManifest, is_valid_plugin_id,
    normalize_plugin_id,
};
use http_body_util::{BodyExt, Full};
use hyper::Request as HyperRequest;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::net::UnixStream;

/// Configuration for a single external plugin (loaded from CLI, env, or `plugins.d/*.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalPluginSpec {
    #[serde(default)]
    pub id: Option<String>,
    pub endpoint: String,
    #[serde(default)]
    pub token_file: Option<PathBuf>,
    #[serde(default)]
    pub admin_only: bool,
    #[serde(default)]
    pub manifest: Option<ExternalPluginDiscovery>,
}

impl ExternalPluginSpec {
    /// Parses CLI/env specs of the form `http://host:port`, `unix:///path.sock`, or `id=endpoint`.
    pub fn parse_spec(raw: &str) -> anyhow::Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("empty external plugin spec");
        }
        let (id, endpoint) = if let Some((left, right)) = trimmed.split_once('=')
            && !left.contains("://")
        {
            let norm = normalize_plugin_id(left);
            if !is_valid_plugin_id(&norm) {
                bail!("invalid external plugin id: {left}");
            }
            (Some(norm), right.trim().to_owned())
        } else {
            (None, trimmed.to_owned())
        };
        if !(endpoint.starts_with("http://")
            || endpoint.starts_with("https://")
            || endpoint.starts_with("unix://"))
        {
            bail!("external plugin endpoint must start with http://, https://, or unix://");
        }
        Ok(Self {
            id,
            endpoint,
            token_file: None,
            admin_only: false,
            manifest: None,
        })
    }
}

/// Loads all `*.toml` external plugin definitions from a directory (e.g. `HALO_PLUGINS_DIR`).
pub fn load_external_specs_from_dir(dir: &Path) -> anyhow::Result<Vec<ExternalPluginSpec>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read plugins dir {}", dir.display()))?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .collect();
    entries.sort();

    let mut out = Vec::with_capacity(entries.len());
    for path in entries {
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let spec: ExternalPluginSpec = toml::from_str(&raw)
            .with_context(|| format!("invalid plugin TOML in {}", path.display()))?;
        out.push(spec);
    }
    Ok(out)
}

#[derive(Clone)]
enum ExternalTransport {
    Http(String),
    Unix(PathBuf),
}

impl ExternalTransport {
    fn parse(endpoint: &str) -> anyhow::Result<Self> {
        if let Some(rest) = endpoint.strip_prefix("unix://") {
            let path = PathBuf::from(rest);
            if rest.is_empty() {
                bail!("empty unix socket path in external plugin endpoint");
            }
            Ok(Self::Unix(path))
        } else if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
            Ok(Self::Http(endpoint.trim_end_matches('/').to_owned()))
        } else {
            bail!("unsupported external plugin endpoint scheme: {endpoint}");
        }
    }
}

struct ExternalPluginEntry {
    id: String,
    transport: ExternalTransport,
    token: TokenFileLoader,
    admin_only: bool,
    upstream_api_prefix: RwLock<String>,
    manifest: RwLock<PluginManifest>,
}

/// Manages external HTTP/UDS plugins, manifest discovery, health checks, and BFF proxying.
pub struct ExternalPluginManager {
    http: reqwest::Client,
    plugins: RwLock<BTreeMap<String, Arc<ExternalPluginEntry>>>,
}

impl ExternalPluginManager {
    pub fn new(http: reqwest::Client, specs: Vec<ExternalPluginSpec>) -> anyhow::Result<Self> {
        let mut map = BTreeMap::new();
        for spec in specs {
            let transport = ExternalTransport::parse(&spec.endpoint)?;
            let upstream_api_prefix = spec
                .manifest
                .as_ref()
                .and_then(|m| m.api_prefix.clone())
                .unwrap_or_default();
            let mut manifest = if let Some(disc) = spec.manifest {
                disc.into_manifest()
            } else {
                let id = spec
                    .id
                    .clone()
                    .unwrap_or_else(|| derive_id_from_endpoint(&spec.endpoint));
                let norm = normalize_plugin_id(&id);
                PluginManifest {
                    id: norm.clone(),
                    title: norm.clone(),
                    description: format!("External plugin ({})", spec.endpoint),
                    icon: "box".to_owned(),
                    accent_hue: None,
                    version: "0.1.0".to_owned(),
                    kind: PluginKind::External,
                    admin_role: halo_protocol::admin_role_for(&norm),
                    admin_only: spec.admin_only,
                    url: None,
                    health_path: Some("/readyz".to_owned()),
                    api_prefix: format!("/bff/v1/ext/{norm}"),
                    nav: Vec::new(),
                    commands: Vec::new(),
                    actions: Vec::new(),
                    healthy: None,
                }
            };
            if let Some(explicit_id) = spec.id {
                let norm = normalize_plugin_id(&explicit_id);
                manifest.id = norm.clone();
                manifest.api_prefix = format!("/bff/v1/ext/{norm}");
            }
            if !is_valid_plugin_id(&manifest.id) {
                bail!("invalid external plugin id: {}", manifest.id);
            }
            let admin_only = spec.admin_only || manifest.admin_only;
            manifest.admin_only = admin_only;
            let id = manifest.id.clone();
            let entry = Arc::new(ExternalPluginEntry {
                id: id.clone(),
                transport,
                token: TokenFileLoader::new(spec.token_file),
                admin_only,
                upstream_api_prefix: RwLock::new(upstream_api_prefix),
                manifest: RwLock::new(manifest),
            });
            map.insert(id, entry);
        }
        Ok(Self {
            http,
            plugins: RwLock::new(map),
        })
    }

    pub fn has_plugin(&self, id: &str) -> bool {
        self.plugins
            .read()
            .map(|m| m.contains_key(id))
            .unwrap_or(false)
    }

    pub fn manifests(&self) -> Vec<PluginManifest> {
        self.plugins
            .read()
            .map(|m| {
                m.values()
                    .filter_map(|e| e.manifest.read().ok().map(|g| g.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn get_manifest(&self, id: &str) -> Option<PluginManifest> {
        let entry = self.plugins.read().ok()?.get(id).cloned()?;
        entry.manifest.read().ok().map(|g| g.clone())
    }

    /// Probes `GET /.well-known/halo-plugin.json` on every configured external plugin.
    pub async fn refresh_discovery(&self) {
        let entries: Vec<Arc<ExternalPluginEntry>> = self
            .plugins
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();

        for entry in entries {
            if let Ok((status, _ct, body)) = self
                .send_raw(
                    &entry,
                    Method::GET,
                    "/.well-known/halo-plugin.json",
                    None,
                    Bytes::new(),
                    &Identity::default(),
                )
                .await
                && status.is_success()
                && let Ok(disc) = serde_json::from_slice::<ExternalPluginDiscovery>(&body)
            {
                let upstream_prefix = disc.api_prefix.clone().unwrap_or_default();
                let mut manifest = disc.into_manifest();
                manifest.id = entry.id.clone();
                manifest.api_prefix = format!("/bff/v1/ext/{}", entry.id);
                manifest.admin_only = entry.admin_only || manifest.admin_only;
                manifest.healthy = Some(true);
                if let Ok(mut guard) = entry.upstream_api_prefix.write() {
                    *guard = upstream_prefix;
                }
                if let Ok(mut guard) = entry.manifest.write() {
                    *guard = manifest;
                }
            }
        }
    }

    /// Probes readiness of every registered external plugin for `/readyz`.
    pub async fn readiness_checks(&self) -> Vec<(String, String)> {
        let entries: Vec<Arc<ExternalPluginEntry>> = self
            .plugins
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();

        let mut out = Vec::with_capacity(entries.len());
        for entry in entries {
            let health_path = entry
                .manifest
                .read()
                .ok()
                .and_then(|m| m.health_path.clone())
                .unwrap_or_else(|| "/readyz".to_owned());
            let status = match &entry.transport {
                ExternalTransport::Http(base) => {
                    let url = format!("{base}/{}", health_path.trim_start_matches('/'));
                    check_readyz(&self.http, &url).await
                }
                ExternalTransport::Unix(_) => {
                    match self
                        .send_raw(
                            &entry,
                            Method::GET,
                            &health_path,
                            None,
                            Bytes::new(),
                            &Identity::default(),
                        )
                        .await
                    {
                        Ok((st, _, _)) if st.is_success() => "ok".to_owned(),
                        Ok((st, _, _)) => format!("http_{}", st.as_u16()),
                        Err(_) => "unreachable".to_owned(),
                    }
                }
            };
            if let Ok(mut guard) = entry.manifest.write() {
                guard.healthy = Some(status == "ok");
            }
            out.push((format!("plugin:{}", entry.id), status));
        }
        out
    }

    /// Proxies `/bff/v1/ext/{plugin_id}/{*rel_path}` with Halo auth, CSRF, and same-origin checks.
    pub async fn proxy_request(
        &self,
        host: &BffHost,
        plugin_id: &str,
        rel_path_and_query: &str,
        method: Method,
        req_headers: &HeaderMap,
        body: Bytes,
    ) -> BffResult<Response> {
        let entry = self
            .plugins
            .read()
            .ok()
            .and_then(|m| m.get(plugin_id).cloned())
            .ok_or_else(|| BffError::not_found(format!("unknown external plugin: {plugin_id}")))?;

        let is_write = !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS);
        let identity = if is_write {
            if entry.admin_only {
                host.require_admin_mutation(req_headers, &entry.id)?
            } else {
                host.require_mutation(req_headers)?
            }
        } else if entry.admin_only {
            host.require_admin(req_headers, &entry.id)?
        } else {
            host.identity(req_headers)
        };

        let (raw_path, query) = rel_path_and_query
            .split_once('?')
            .map(|(p, q)| (p, Some(q)))
            .unwrap_or((rel_path_and_query, None));
        let clean_rel = raw_path.trim_start_matches('/');
        if clean_rel.contains("..") {
            return Err(BffError::bad_request("invalid plugin proxy path"));
        }
        let base_prefix = entry
            .upstream_api_prefix
            .read()
            .map(|g| g.trim_end_matches('/').to_owned())
            .unwrap_or_default();
        let mut upstream_path = if base_prefix.is_empty() {
            format!("/{clean_rel}")
        } else {
            format!("{base_prefix}/{clean_rel}")
        };
        if let Some(q) = query
            && !q.is_empty()
        {
            upstream_path.push('?');
            upstream_path.push_str(q);
        }

        let content_type = req_headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok());
        let (status, resp_ct, resp_bytes) = self
            .send_raw(
                &entry,
                method,
                &upstream_path,
                content_type,
                body,
                &identity,
            )
            .await?;

        let mut out_headers = HeaderMap::new();
        if let Ok(val) = HeaderValue::from_str(&resp_ct) {
            out_headers.insert(header::CONTENT_TYPE, val);
        }
        out_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        Ok((status, out_headers, Body::from(resp_bytes)).into_response())
    }

    async fn send_raw(
        &self,
        entry: &ExternalPluginEntry,
        method: Method,
        path_and_query: &str,
        content_type: Option<&str>,
        body: Bytes,
        identity: &Identity,
    ) -> BffResult<(StatusCode, String, Bytes)> {
        let groups_csv: String = identity.roles.iter().cloned().collect::<Vec<_>>().join(",");

        match &entry.transport {
            ExternalTransport::Http(base) => {
                let url = format!("{base}{path_and_query}");
                for attempt in 0..2 {
                    let mut req = self
                        .http
                        .request(method.clone(), &url)
                        .timeout(Duration::from_secs(15))
                        .header("x-halo-plugin-id", &entry.id);
                    if let Some(user) = &identity.user {
                        req = req.header("x-forwarded-user", user);
                    }
                    if !groups_csv.is_empty() {
                        req = req.header("x-forwarded-groups", &groups_csv);
                    }
                    let tok = if attempt == 0 {
                        entry.token.get()
                    } else {
                        entry.token.reload()
                    };
                    if let Some(bearer) = tok {
                        req = req.bearer_auth(bearer);
                    }
                    if let Some(ct) = content_type {
                        req = req.header(header::CONTENT_TYPE, ct);
                    }
                    if !body.is_empty() {
                        req = req.body(body.clone());
                    }
                    let resp = req.send().await.map_err(|e| {
                        BffError::upstream(format!("external plugin {} failed: {e}", entry.id))
                    })?;
                    let status = resp.status();
                    if status == StatusCode::UNAUTHORIZED
                        && attempt == 0
                        && entry.token.path().is_some()
                    {
                        continue;
                    }
                    let ct = resp
                        .headers()
                        .get(header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("application/json")
                        .to_owned();
                    let bytes = resp.bytes().await.unwrap_or_default();
                    return Ok((status, ct, bytes));
                }
                Err(BffError::unauthorized("external plugin rejected token"))
            }
            ExternalTransport::Unix(sock_path) => {
                let stream = UnixStream::connect(sock_path).await.map_err(|e| {
                    BffError::upstream(format!(
                        "external plugin {} socket {} connect failed: {e}",
                        entry.id,
                        sock_path.display()
                    ))
                })?;
                let io = TokioIo::new(stream);
                let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
                    .await
                    .map_err(|e| BffError::upstream(format!("UDS handshake failed: {e}")))?;
                tokio::spawn(async move {
                    let _ = conn.await;
                });

                let mut builder = HyperRequest::builder()
                    .method(method)
                    .uri(path_and_query)
                    .header("host", "localhost")
                    .header("x-halo-plugin-id", &entry.id);
                if let Some(user) = &identity.user {
                    builder = builder.header("x-forwarded-user", user);
                }
                if !groups_csv.is_empty() {
                    builder = builder.header("x-forwarded-groups", &groups_csv);
                }
                if let Some(tok) = entry.token.get() {
                    builder = builder.header("authorization", format!("Bearer {tok}"));
                }
                if let Some(ct) = content_type {
                    builder = builder.header("content-type", ct);
                }
                let req = builder
                    .body(Full::new(body))
                    .map_err(|e| BffError::internal(e.to_string()))?;
                let resp = sender
                    .send_request(req)
                    .await
                    .map_err(|e| BffError::upstream(format!("UDS request failed: {e}")))?;
                let status = resp.status();
                let ct = resp
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/json")
                    .to_owned();
                let bytes = resp
                    .into_body()
                    .collect()
                    .await
                    .map(|c| c.to_bytes())
                    .unwrap_or_default();
                Ok((status, ct, bytes))
            }
        }
    }
}

fn derive_id_from_endpoint(endpoint: &str) -> String {
    if let Some(rest) = endpoint.strip_prefix("unix://")
        && let Some(stem) = Path::new(rest).file_stem().and_then(|s| s.to_str())
    {
        let clean: String = stem
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-' || *c == '_')
            .take(32)
            .collect();
        if !clean.is_empty() {
            return clean;
        }
    }
    "ext".to_owned()
}

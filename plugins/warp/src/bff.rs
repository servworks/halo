//! Warp BFF plugin: control client, HMAC-signed `/internal/v1/*` admin commands, and read-only SQLite snapshots.

use crate::protocol::{
    AuditLogEntry, AuditVerifyResult, FileTransfer, KillSshReq, MintEnrollTokenReq,
    MintServiceTokenReq, MintedWarpToken, PostureRecheckReq, SshRecording, SshSession,
    StopServeReq, StopTunnelReq, TransferActionReq, WarpDevice, WarpEdge, WarpEnrollmentToken,
    WarpNetwork, WarpOpsStatus, WarpOrg, WarpPolicyRule, WarpRelay, WarpServe, WarpSnapshot,
    WarpStats, WarpTunnel,
};
use axum::{
    Json, Router,
    extract::{Path as AxumPath, State},
    http::HeaderMap,
    routing::{get, post},
};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    check_readyz, env_cred_or_path, env_path, env_str, fetch_readyz, proxy_add_ssh_key,
    proxy_delete_ssh_key, proxy_list_ssh_keys, send_text_with_token, unix_now,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem, routes::encode_segment,
};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::Method;
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone)]
pub struct WarpPluginConfig {
    pub control_url: String,
    pub admin_url: String,
    pub service_secret_file: Option<PathBuf>,
    pub token_file: Option<PathBuf>,
    pub sqlite_path: Option<PathBuf>,
    pub warp_bin: String,
    pub database_url: Option<String>,
    pub server_config: Option<PathBuf>,
    pub edge_domain: String,
    pub recordings_dir: Option<PathBuf>,
    pub cache_ttl_secs: u64,
}

impl Default for WarpPluginConfig {
    fn default() -> Self {
        Self {
            control_url: "http://127.0.0.1:9090".to_owned(),
            admin_url: "http://127.0.0.1:9091".to_owned(),
            service_secret_file: None,
            token_file: None,
            sqlite_path: None,
            warp_bin: "warp".to_owned(),
            database_url: None,
            server_config: None,
            edge_domain: "edge.bresilla.com".to_owned(),
            recordings_dir: None,
            cache_ttl_secs: 3,
        }
    }
}

impl WarpPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = env_str("WARP_CONTROL_URL") {
            cfg.control_url = v;
        }
        if let Some(v) = env_str("WARP_ADMIN_URL") {
            cfg.admin_url = v;
        }
        cfg.service_secret_file =
            env_cred_or_path("WARP_SERVICE_SECRET_FILE", "warp-service-secret");
        cfg.sqlite_path = env_path("WARP_SQLITE_PATH").or_else(|| {
            let p = PathBuf::from("/var/lib/warp/warp.db");
            if p.is_file() { Some(p) } else { None }
        });
        if let Some(v) = env_str("WARP_BIN") {
            cfg.warp_bin = v;
        }
        cfg.database_url = env_str("WARP_DATABASE_URL").or_else(|| env_str("DATABASE_URL"));
        cfg.server_config = env_path("WARP_SERVER_CONFIG");
        cfg.token_file = env_cred_or_path("WARP_TOKEN_FILE", "warp-token");
        if let Some(v) = env_str("WARP_EDGE_DOMAIN") {
            cfg.edge_domain = v;
        }
        cfg.recordings_dir = env_path("WARP_RECORDINGS_DIR");
        if let Some(v) = env_str("HALO_CACHE_TTL_SECS")
            && let Ok(secs) = v.parse::<u64>()
        {
            cfg.cache_ttl_secs = secs;
        }
        cfg
    }
}

pub struct WarpPlugin {
    backend: Arc<WarpBackend>,
}

impl WarpPlugin {
    pub fn new(cfg: WarpPluginConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let cache = BffCache::new(Duration::from_secs(cfg.cache_ttl_secs.max(1)), 512);
        let backend = WarpBackend::new(
            http,
            cfg.control_url,
            cfg.admin_url,
            TokenFileLoader::new(cfg.service_secret_file),
            TokenFileLoader::new(cfg.token_file),
            cfg.sqlite_path,
            cfg.warp_bin,
            cfg.database_url,
            cfg.server_config,
            cfg.edge_domain,
            cfg.recordings_dir,
            cache,
        );
        Self {
            backend: Arc::new(backend),
        }
    }

    pub fn from_env() -> Self {
        Self::new(WarpPluginConfig::from_env())
    }

    pub fn backend(&self) -> &WarpBackend {
        &self.backend
    }
}

struct WarpRouteState {
    host: Arc<BffHost>,
    backend: Arc<WarpBackend>,
}

impl HaloBffPlugin for WarpPlugin {
    fn id(&self) -> &'static str {
        "warp"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let state = Arc::new(WarpRouteState {
            host,
            backend: Arc::clone(&self.backend),
        });
        Ok(Router::new()
            .route("/bff/v1/warp/snapshot", get(warp_snapshot))
            .route("/bff/v1/warp/ssh/kill", post(warp_kill_ssh))
            .route("/bff/v1/warp/ssh/{id}/recording", get(warp_ssh_recording))
            .route("/bff/v1/warp/tunnels/stop", post(warp_stop_tunnel))
            .route("/bff/v1/warp/serves/stop", post(warp_stop_serve))
            .route("/bff/v1/warp/transfers/accept", post(warp_accept_transfer))
            .route("/bff/v1/warp/transfers/reject", post(warp_reject_transfer))
            .route("/bff/v1/warp/posture/recheck", post(warp_recheck_posture))
            .route("/bff/v1/warp/enroll-tokens", post(warp_mint_enroll_token))
            .route("/bff/v1/warp/service-tokens", post(warp_mint_service_token))
            .route("/bff/v1/warp/audit/verify", post(warp_verify_audit))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        Box::pin(async move {
            let url = format!("{}/readyz", self.backend.control_url);
            let status = check_readyz(&self.backend.http, &url).await;
            ("warp".to_owned(), status)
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

async fn warp_snapshot(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<WarpSnapshot>> {
    let _ = state.host.require_admin(&headers, "warp")?;
    Ok(Json(state.backend.snapshot().await?))
}

async fn warp_kill_ssh(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<KillSshReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.kill_ssh(&req).await?))
}

async fn warp_ssh_recording(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<SshRecording>> {
    let _ = state.host.require_admin(&headers, "warp")?;
    Ok(Json(state.backend.ssh_recording(&id).await?))
}

async fn warp_stop_tunnel(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<StopTunnelReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.stop_tunnel(&req).await?))
}

async fn warp_stop_serve(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<StopServeReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.stop_serve(&req).await?))
}

async fn warp_accept_transfer(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<TransferActionReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.accept_transfer(&req).await?))
}

async fn warp_reject_transfer(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<TransferActionReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.reject_transfer(&req).await?))
}

async fn warp_recheck_posture(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PostureRecheckReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.recheck_posture(&req).await?))
}

async fn warp_mint_enroll_token(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<MintEnrollTokenReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.mint_enroll_token(&req).await?))
}

async fn warp_mint_service_token(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<MintServiceTokenReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.mint_service_token(&req).await?))
}

async fn warp_verify_audit(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<AuditVerifyResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.verify_audit().await?))
}

pub struct WarpBackend {
    http: reqwest::Client,
    control_url: String,
    admin_url: String,
    service_secret: TokenFileLoader,
    token: TokenFileLoader,
    sqlite_path: Option<PathBuf>,
    warp_bin: String,
    database_url: Option<String>,
    server_config: Option<PathBuf>,
    edge_domain: String,
    recordings_dir: Option<PathBuf>,
    cache: BffCache,
}

impl WarpBackend {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        http: reqwest::Client,
        control_url: String,
        admin_url: String,
        service_secret: TokenFileLoader,
        token: TokenFileLoader,
        sqlite_path: Option<PathBuf>,
        warp_bin: String,
        database_url: Option<String>,
        server_config: Option<PathBuf>,
        edge_domain: String,
        recordings_dir: Option<PathBuf>,
        cache: BffCache,
    ) -> Self {
        Self {
            http,
            control_url: control_url.trim_end_matches('/').to_owned(),
            admin_url: admin_url.trim_end_matches('/').to_owned(),
            service_secret,
            token,
            sqlite_path,
            warp_bin,
            database_url,
            server_config,
            edge_domain,
            recordings_dir,
            cache,
        }
    }

    async fn run_warp_admin_raw(&self, args: &[String]) -> BffResult<(bool, String, String)> {
        let mut cmd = Command::new(&self.warp_bin);
        cmd.arg("admin").arg("--json");
        if let Some(db_url) = &self.database_url {
            cmd.arg("--database-url").arg(db_url);
        } else if let Some(db_path) = &self.sqlite_path {
            cmd.arg("--database-url")
                .arg(format!("sqlite://{}?mode=rwc", db_path.display()));
        }
        if let Some(cfg_path) = &self.server_config {
            cmd.arg("--config").arg(cfg_path);
        }
        cmd.args(args);
        let out = cmd
            .output()
            .await
            .map_err(|e| BffError::upstream(format!("failed to invoke warp admin: {e}")))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        Ok((out.status.success(), stdout, stderr))
    }

    async fn run_warp_admin_json(&self, args: &[String]) -> BffResult<serde_json::Value> {
        let (ok, stdout, stderr) = self.run_warp_admin_raw(args).await?;
        if !ok {
            let msg = if stderr.trim().is_empty() {
                stdout.trim().to_owned()
            } else {
                stderr.trim().to_owned()
            };
            return Err(BffError::upstream(format!("warp admin failed: {msg}")));
        }
        serde_json::from_str(&stdout)
            .map_err(|e| BffError::upstream(format!("invalid warp admin JSON: {e}")))
    }

    /// Signs and sends a live admin command to Warp's `/internal/v1/*` HMAC-authenticated API.
    pub async fn signed_admin_post(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> BffResult<serde_json::Value> {
        let secret = self
            .service_secret
            .get()
            .ok_or_else(|| BffError::internal("WARP_SERVICE_SECRET_FILE is not configured"))?;
        let body_bytes = serde_json::to_vec(body)
            .map_err(|e| BffError::internal(format!("serialize error: {e}")))?;
        let (ts, nonce, sig) = sign_warp_internal_request(&secret, "POST", path, &body_bytes)?;
        let url = format!("{}{path}", self.admin_url);
        let res = self
            .http
            .post(&url)
            .header("content-type", "application/json")
            .header("x-warp-timestamp", &ts)
            .header("x-warp-nonce", &nonce)
            .header("x-warp-signature", &sig)
            .body(body_bytes)
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("warp admin request failed: {e}")))?;
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(BffError::from_upstream_response(status, &text));
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "ok": true })))
    }

    pub async fn snapshot(&self) -> BffResult<WarpSnapshot> {
        const KEY: &str = "warp:snapshot";
        if let Some(cached) = self.cache.get_json::<WarpSnapshot>(KEY).await {
            return Ok(cached);
        }
        let readyz = fetch_readyz(&self.http, &self.control_url, "warp").await;
        let mut snap = if let Some(ref db_path) = self.sqlite_path
            && db_path.is_file()
        {
            let p = db_path.clone();
            tokio::task::spawn_blocking(move || read_warp_sqlite_snapshot(&p))
                .await
                .map_err(|e| BffError::internal(format!("sqlite snapshot task failed: {e}")))?
                .unwrap_or_default()
        } else if let Ok(val) = self.run_warp_admin_json(&["snapshot".to_owned()]).await {
            serde_json::from_value(val).unwrap_or_default()
        } else {
            WarpSnapshot::default()
        };

        snap.ops = WarpOpsStatus {
            control_url: self.control_url.clone(),
            edge_domain: self.edge_domain.clone(),
            posture_enforcement: "monitor".to_owned(),
            last_audit_ok: true,
            last_audit_events: snap.audit_logs.len() as u64,
            readyz,
        };
        self.cache.put_json(KEY, &snap).await;
        Ok(snap)
    }

    pub async fn kill_ssh(&self, req: &KillSshReq) -> BffResult<ActionResult> {
        let body = serde_json::json!({
            "session_id": req.session_id,
            "reason": req.reason.as_deref().unwrap_or("terminated by admin"),
        });
        self.signed_admin_post("/internal/v1/ssh/kill-session", &body)
            .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("SSH session {} terminated", req.session_id),
            redirect: None,
        })
    }

    pub async fn stop_tunnel(&self, req: &StopTunnelReq) -> BffResult<ActionResult> {
        self.signed_admin_post(
            "/internal/v1/tunnels/stop",
            &serde_json::json!({ "tunnel_id": req.tunnel_id }),
        )
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("tunnel {} stopped", req.tunnel_id),
            redirect: None,
        })
    }

    pub async fn stop_serve(&self, req: &StopServeReq) -> BffResult<ActionResult> {
        self.signed_admin_post(
            "/internal/v1/serves/stop",
            &serde_json::json!({ "serve_id": req.serve_id }),
        )
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("serve {} stopped", req.serve_id),
            redirect: None,
        })
    }

    pub async fn accept_transfer(&self, req: &TransferActionReq) -> BffResult<ActionResult> {
        self.signed_admin_post(
            "/internal/v1/transfers/accept",
            &serde_json::json!({ "transfer_id": req.transfer_id }),
        )
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("transfer {} accepted", req.transfer_id),
            redirect: None,
        })
    }

    pub async fn reject_transfer(&self, req: &TransferActionReq) -> BffResult<ActionResult> {
        self.signed_admin_post(
            "/internal/v1/transfers/reject",
            &serde_json::json!({ "transfer_id": req.transfer_id }),
        )
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("transfer {} rejected", req.transfer_id),
            redirect: None,
        })
    }

    pub async fn recheck_posture(&self, req: &PostureRecheckReq) -> BffResult<ActionResult> {
        self.signed_admin_post(
            "/internal/v1/posture/recheck",
            &serde_json::json!({ "endpoint_id": req.endpoint_id }),
        )
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("posture recheck sent to {}", req.endpoint_id),
            redirect: None,
        })
    }

    /// Mints an enrollment token via `warp admin --json enroll-token create`.
    pub async fn mint_enroll_token(&self, req: &MintEnrollTokenReq) -> BffResult<MintedWarpToken> {
        let ttl_minutes = (req.ttl_seconds / 60).max(1);
        let mut args = vec![
            "enroll-token".to_owned(),
            "create".to_owned(),
            "--network".to_owned(),
            req.network_id.clone(),
            "--ttl-minutes".to_owned(),
            ttl_minutes.to_string(),
        ];
        for tag in &req.tags {
            args.push("--tag".to_owned());
            args.push(tag.clone());
        }
        let val = self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(MintedWarpToken {
            kind: "enroll-token".to_owned(),
            token: val
                .get("token")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            control_url: Some(self.control_url.clone()),
            relay_url: None,
            edge_url: None,
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
        })
    }

    /// Mints a relay, edge, or PQ auth token via `warp admin --json`.
    pub async fn mint_service_token(
        &self,
        req: &MintServiceTokenReq,
    ) -> BffResult<MintedWarpToken> {
        let ttl_secs = req.ttl_seconds.unwrap_or(3600);
        let ttl_minutes = (ttl_secs / 60).max(1);
        let (args, real_relay, real_edge) = match req.kind.as_str() {
            "relay" => {
                let relay_url = req.url.clone().unwrap_or_else(|| self.control_url.clone());
                let a = if is_uuid_like(&req.name) {
                    vec![
                        "relay".to_owned(),
                        "token".to_owned(),
                        req.name.clone(),
                        "--ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                    ]
                } else {
                    vec![
                        "relay".to_owned(),
                        "create".to_owned(),
                        "--name".to_owned(),
                        req.name.clone(),
                        "--url".to_owned(),
                        relay_url.clone(),
                        "--region".to_owned(),
                        req.region.clone().unwrap_or_else(|| "default".to_owned()),
                        "--token-ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                    ]
                };
                (a, Some(relay_url), None)
            }
            "edge" => {
                let edge_url = req
                    .url
                    .clone()
                    .unwrap_or_else(|| format!("https://{}", self.edge_domain));
                let a = if is_uuid_like(&req.name) {
                    vec![
                        "edge".to_owned(),
                        "token".to_owned(),
                        req.name.clone(),
                        "--ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                    ]
                } else {
                    vec![
                        "edge".to_owned(),
                        "create".to_owned(),
                        "--org".to_owned(),
                        "default".to_owned(),
                        "--name".to_owned(),
                        req.name.clone(),
                        "--domain".to_owned(),
                        self.edge_domain.clone(),
                        "--region".to_owned(),
                        req.region.clone().unwrap_or_else(|| "default".to_owned()),
                        "--token-ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                    ]
                };
                (a, None, Some(edge_url))
            }
            _ => (
                vec![
                    "token".to_owned(),
                    "create".to_owned(),
                    "--sub".to_owned(),
                    req.name.clone(),
                    "--name".to_owned(),
                    req.name.clone(),
                    "--ttl".to_owned(),
                    format!("{}s", ttl_secs.max(60)),
                ],
                None,
                None,
            ),
        };
        let val = self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(MintedWarpToken {
            kind: req.kind.clone(),
            token: val
                .get("token")
                .or_else(|| val.get("registration_token"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            control_url: Some(self.control_url.clone()),
            relay_url: real_relay,
            edge_url: real_edge,
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
        })
    }

    /// Verifies audit hash-chain integrity via `warp admin --json audit verify`, parsing JSON even on non-zero exit.
    pub async fn verify_audit(&self) -> BffResult<AuditVerifyResult> {
        let args = vec!["audit".to_owned(), "verify".to_owned()];
        let (ok_status, stdout, stderr) = self.run_warp_admin_raw(&args).await?;
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&stdout) {
            return Ok(AuditVerifyResult {
                ok: val
                    .get("ok")
                    .or_else(|| val.get("valid"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(ok_status),
                events_checked: val
                    .get("events_checked")
                    .or_else(|| val.get("events"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                broken_at: val.get("broken_at").and_then(|v| v.as_u64()),
                message: val
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or(if ok_status {
                        "audit chain valid"
                    } else {
                        "audit chain broken"
                    })
                    .to_owned(),
            });
        }
        let msg = if !stdout.trim().is_empty() {
            stdout.trim().chars().take(240).collect()
        } else if !stderr.trim().is_empty() {
            stderr.trim().chars().take(240).collect()
        } else {
            "audit verification finished".to_owned()
        };
        Ok(AuditVerifyResult {
            ok: ok_status,
            events_checked: 0,
            broken_at: None,
            message: msg,
        })
    }

    pub async fn ssh_recording(&self, session_id: &str) -> BffResult<SshRecording> {
        if !halo_core::format::validate_slug(session_id) {
            return Err(BffError::bad_request("invalid SSH session ID"));
        }
        if let Some(ref dir) = self.recordings_dir {
            for ext in ["cast", "jsonl", "log"] {
                let candidate = dir.join(format!("{session_id}.{ext}"));
                if candidate.is_file() {
                    let content = tokio::fs::read_to_string(&candidate).await.map_err(|e| {
                        BffError::internal(format!("failed to read recording: {e}"))
                    })?;
                    return Ok(SshRecording {
                        session_id: session_id.to_owned(),
                        format: if ext == "cast" {
                            "asciicast-v2"
                        } else {
                            "text"
                        }
                        .to_owned(),
                        content,
                    });
                }
            }
        }
        let url = format!(
            "{}/v1/ssh-recordings/{}/cast",
            self.control_url,
            encode_segment(session_id)
        );
        let content =
            send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &[]).await?;
        Ok(SshRecording {
            session_id: session_id.to_owned(),
            format: "asciicast-v2".to_owned(),
            content,
        })
    }

    pub async fn list_ssh_keys(&self) -> BffResult<Vec<SshKeyItem>> {
        proxy_list_ssh_keys(&self.http, &self.token, &self.control_url, &[]).await
    }

    pub async fn add_ssh_key(&self, req: &CreateSshKeyReq) -> BffResult<SshKeyItem> {
        proxy_add_ssh_key(&self.http, &self.token, &self.control_url, req, &[]).await
    }

    pub async fn delete_ssh_key(&self, id: &str) -> BffResult<()> {
        proxy_delete_ssh_key(&self.http, &self.token, &self.control_url, id, &[]).await
    }
}

/// Computes Warp's canonical HMAC-SHA256 internal admin headers matching `service_auth.rs`.
pub fn sign_warp_internal_request(
    secret: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> BffResult<(String, String, String)> {
    if secret.len() < 32 {
        return Err(BffError::internal(
            "WARP_SERVICE_SECRET must be at least 32 characters",
        ));
    }
    let timestamp = unix_now().to_string();
    let mut nonce_raw = [0u8; 16];
    rand::fill(&mut nonce_raw);
    let nonce = hex::encode(nonce_raw);
    let body_hash = hex::encode(Sha256::digest(body));
    let canonical = format!("{method}\n{path}\n{timestamp}\n{nonce}\n{body_hash}");
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(secret.as_bytes())
        .map_err(|_| BffError::internal("failed to initialize HMAC"))?;
    mac.update(canonical.as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    Ok((timestamp, nonce, sig))
}

pub use sign_warp_internal_request as sign_warp_request;

/// Reads a consistent read-only snapshot from Warp's SQLite database when co-located.
pub fn read_warp_sqlite_snapshot(path: &Path) -> anyhow::Result<WarpSnapshot> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut snap = WarpSnapshot::default();

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, slug, quick_enroll_enabled, snapshot_version, created_at FROM organizations",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpOrg {
            id: r.get(0)?,
            name: r.get(1)?,
            slug: r.get(2)?,
            quick_enroll_enabled: r.get::<_, i64>(3).unwrap_or(0) != 0,
            snapshot_version: r.get(4).unwrap_or(0),
            created_at: r.get(5).unwrap_or_default(),
        })
    }) {
        snap.organizations = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, name, cidr, mtu, default_action, version, created_at FROM networks",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpNetwork {
            id: r.get(0)?,
            organization_id: r.get(1)?,
            name: r.get(2)?,
            cidr: r.get(3)?,
            mtu: r.get::<_, i64>(4).unwrap_or(1280) as u32,
            default_action: r.get(5).unwrap_or_else(|_| "deny".to_owned()),
            version: r.get(6).unwrap_or(0),
            created_at: r.get(7).unwrap_or_default(),
        })
    }) {
        snap.networks = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT endpoint_id, organization_id, name, device_type, tenant_ipv6, public_ip, agent_connected, last_seen FROM devices",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpDevice {
            endpoint_id: r.get(0)?,
            organization_id: r.get(1)?,
            name: r.get(2)?,
            device_type: r.get(3).unwrap_or_default(),
            tenant_ipv6: r.get(4).unwrap_or_default(),
            public_ip: r.get(5).ok(),
            agent_connected: r.get::<_, i64>(6).unwrap_or(0) != 0,
            last_seen: r.get(7).unwrap_or_default(),
            ..Default::default()
        })
    }) {
        snap.devices = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, name, kind, region, domain, public_ip, capacity_limit, active_tunnels, status, last_heartbeat_at, created_at FROM edges",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpEdge {
            id: r.get(0)?,
            organization_id: r.get(1)?,
            name: r.get(2)?,
            kind: r.get(3).unwrap_or_default(),
            region: r.get(4).unwrap_or_default(),
            domain: r.get(5).unwrap_or_default(),
            public_ip: r.get(6).ok(),
            capacity_limit: r.get::<_, i64>(7).unwrap_or(0) as u32,
            active_tunnels: r.get::<_, i64>(8).unwrap_or(0) as u32,
            status: r.get(9).unwrap_or_default(),
            last_heartbeat_at: r.get(10).ok(),
            created_at: r.get(11).unwrap_or_default(),
        })
    }) {
        snap.edges = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, name, url, region, status, qad_enabled, access_mode, last_heartbeat_at, created_at FROM relays",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpRelay {
            id: r.get(0)?,
            organization_id: r.get(1).ok(),
            name: r.get(2)?,
            url: r.get(3)?,
            region: r.get(4).unwrap_or_default(),
            status: r.get(5).unwrap_or_default(),
            qad_enabled: r.get::<_, i64>(6).unwrap_or(0) != 0,
            access_mode: r.get(7).unwrap_or_default(),
            last_heartbeat_at: r.get(8).ok(),
            created_at: r.get(9).unwrap_or_default(),
        })
    }) {
        snap.relays = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, network_id, endpoint_id, edge_id, local_port, protocol, subdomain, public_hostname, status, error_message, expires_at, created_at FROM tunnels",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpTunnel {
            id: r.get(0)?,
            organization_id: r.get(1)?,
            network_id: r.get(2)?,
            endpoint_id: r.get(3)?,
            edge_id: r.get(4).ok(),
            local_port: r.get::<_, i64>(5).unwrap_or(0) as u16,
            protocol: r.get(6).unwrap_or_default(),
            subdomain: r.get(7).unwrap_or_default(),
            public_hostname: r.get(8).unwrap_or_default(),
            status: r.get(9).unwrap_or_default(),
            error_message: r.get(10).ok(),
            expires_at: r.get(11).ok(),
            created_at: r.get(12).unwrap_or_default(),
        })
    }) {
        snap.tunnels = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, network_id, endpoint_id, local_port, protocol, internal_hostname, access_mode, status, active_sessions, created_at FROM serves",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpServe {
            id: r.get(0)?,
            organization_id: r.get(1)?,
            network_id: r.get(2)?,
            endpoint_id: r.get(3)?,
            local_port: r.get::<_, i64>(4).unwrap_or(0) as u16,
            protocol: r.get(5).unwrap_or_default(),
            internal_hostname: r.get(6).unwrap_or_default(),
            access_mode: r.get(7).unwrap_or_default(),
            allowed_tags: Vec::new(),
            status: r.get(8).unwrap_or_default(),
            active_sessions: r.get::<_, i64>(9).unwrap_or(0) as u32,
            created_at: r.get(10).unwrap_or_default(),
        })
    }) {
        snap.serves = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, source_endpoint_id, target_endpoint_id, target_user, status, recorded, started_at, ended_at FROM ssh_sessions",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(SshSession {
            id: r.get(0)?,
            organization_id: r.get(1)?,
            source_endpoint_id: r.get(2)?,
            target_endpoint_id: r.get(3)?,
            target_user: r.get(4)?,
            status: r.get(5)?,
            recorded: r.get::<_, i64>(6).unwrap_or(0) != 0,
            started_at: r.get(7).unwrap_or_default(),
            ended_at: r.get(8).ok(),
        })
    }) {
        snap.ssh_sessions = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, sender_endpoint_id, receiver_endpoint_id, filename, size_bytes, status, created_at FROM file_transfers",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(FileTransfer {
            id: r.get(0)?,
            organization_id: r.get(1)?,
            sender_endpoint_id: r.get(2)?,
            receiver_endpoint_id: r.get(3)?,
            filename: r.get(4)?,
            size_bytes: r.get::<_, i64>(5).unwrap_or(0) as u64,
            status: r.get(6).unwrap_or_default(),
            created_at: r.get(7).unwrap_or_default(),
        })
    }) {
        snap.transfers = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT token_hash, organization_id, network_id, expires_at, used_at, created_at FROM enrollment_tokens",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpEnrollmentToken {
            token_hash: r.get(0)?,
            organization_id: r.get(1)?,
            network_id: r.get(2)?,
            tags: Vec::new(),
            expires_at: r.get(3).unwrap_or_default(),
            used_at: r.get(4).ok(),
            created_at: r.get(5).unwrap_or_default(),
        })
    }) {
        snap.enrollment_tokens = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, organization_id, network_id, name, action, src, dst, protocol, ports, priority, enabled FROM policies",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(WarpPolicyRule {
            id: r.get(0)?,
            organization_id: r.get(1)?,
            network_id: r.get(2).ok(),
            name: r.get(3)?,
            action: r.get(4)?,
            src: r.get(5)?,
            dst: r.get(6)?,
            protocol: r.get(7)?,
            ports: r.get(8)?,
            priority: r.get(9).unwrap_or(0),
            enabled: r.get::<_, i64>(10).unwrap_or(1) != 0,
        })
    }) {
        snap.policies = rows.flatten().collect();
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT sequence, time, actor, action, resource, outcome, detail FROM audit_logs ORDER BY sequence DESC LIMIT 100",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(AuditLogEntry {
            sequence: r.get::<_, i64>(0).unwrap_or(0) as u64,
            time: r.get(1).unwrap_or_default(),
            actor: r.get(2).unwrap_or_default(),
            action: r.get(3).unwrap_or_default(),
            resource: r.get(4).unwrap_or_default(),
            outcome: r.get(5).unwrap_or_default(),
            detail: r.get(6).unwrap_or_default(),
        })
    }) {
        snap.audit_logs = rows.flatten().collect();
    }

    snap.stats = WarpStats {
        organizations: snap.organizations.len() as u64,
        networks: snap.networks.len() as u64,
        devices_total: snap.devices.len() as u64,
        devices_online: snap.devices.iter().filter(|d| d.agent_connected).count() as u64,
        edges_total: snap.edges.len() as u64,
        edges_healthy: snap.edges.iter().filter(|e| e.status == "healthy").count() as u64,
        relays_total: snap.relays.len() as u64,
        relays_healthy: snap.relays.iter().filter(|r| r.status == "healthy").count() as u64,
        tunnels_total: snap.tunnels.len() as u64,
        tunnels_active: snap.tunnels.iter().filter(|t| t.status == "active").count() as u64,
        enrollment_tokens_active: snap
            .enrollment_tokens
            .iter()
            .filter(|t| t.used_at.is_none())
            .count() as u64,
        policies: snap.policies.len() as u64,
    };

    Ok(snap)
}

fn is_uuid_like(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter().all(|c| c.is_ascii_hexdigit() || *c == b'-')
}

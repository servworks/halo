//! Warp BFF plugin: control client, HMAC-signed `/internal/v1/*` admin commands, CLI operations, and SQLite snapshots.

mod sqlite;
mod validate;

pub use sqlite::read_warp_sqlite_snapshot;

use crate::protocol::{
    AddDomainReq, AddHostnameRouteReq, AddNodeGroupReq, AddP2pFirewallRuleReq, AddPolicyRuleReq,
    AddPostureDefReq, AddRoleReq, AddSshPolicyReq, AddSubnetRouteReq, AddTagDefReq,
    AddTunnelRuleReq, AuditVerifyResult, CreateApiKeyReq, CreateEdgeReq, CreateNetworkReq,
    CreateOrgReq, CreateP2pMeshReq, CreateRelayReq, CreateServeReq, CreateTunnelReq,
    DeviceConsentReq, DeviceExitNodeReq, DeviceLabelReq, DeviceTagReq, DirectFirewallRule,
    DirectJoinRequest, DirectMesh, DirectPeer, InviteUserReq, JoinP2pMeshReq, KillSshReq,
    MigrationResult, MintEnrollTokenReq, MintP2pInviteReq, MintServiceTokenReq, MintTtlReq,
    MintedWarpToken, P2pPeerActionReq, PolicySimResult, PostureRecheckReq,
    RemoveP2pFirewallRuleReq, RotateCaReq, SetPostureEnforcementReq, SetUserRoleReq,
    SimulatePolicyReq, SshRecording, StopServeReq, StopTunnelReq, TransferActionReq, UpgradeP2pReq,
    VerifyAuditReq, WarpSnapshot, build_edge_register_command, build_enroll_command,
    build_hosts_export, build_p2p_join_command, build_relay_run_command, build_ssh_export,
    build_upgrade_command, simulate_policy,
};
use axum::{
    Json, Router,
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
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
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use validate::{
    assert_cidr, assert_domain, assert_duration, assert_edge_name, assert_host, assert_https_url,
    assert_id, assert_ip, assert_label_key, assert_net_name, assert_org_slug, assert_ports,
    assert_range, assert_safe_text, assert_selector, assert_tag, assert_token,
};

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
    pub state_dir: Option<PathBuf>,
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
            state_dir: None,
            cache_ttl_secs: 3,
        }
    }
}

impl WarpPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = env_str("WARP_CONTROL_URL").or_else(|| env_str("CONTROL_PLANE_URL")) {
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
        cfg.state_dir = env_path("WARP_STATE_DIR");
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
            cfg.state_dir,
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
            .route(
                "/bff/v1/warp/export/snapshot.json",
                get(warp_export_snapshot),
            )
            .route("/bff/v1/warp/export/hosts", get(warp_export_hosts))
            .route("/bff/v1/warp/export/ssh-config", get(warp_export_ssh))
            // Orgs & Networks
            .route("/bff/v1/warp/orgs", post(warp_create_org))
            .route("/bff/v1/warp/orgs/{id}", delete(warp_delete_org))
            .route("/bff/v1/warp/networks", post(warp_create_network))
            .route("/bff/v1/warp/networks/{id}", delete(warp_delete_network))
            // Enrollment & Service Tokens
            .route("/bff/v1/warp/enroll-tokens", post(warp_mint_enroll_token))
            .route(
                "/bff/v1/warp/enroll-tokens/{hash}",
                delete(warp_revoke_enroll_token),
            )
            .route("/bff/v1/warp/service-tokens", post(warp_mint_service_token))
            // Devices
            .route(
                "/bff/v1/warp/devices/{id}/approve",
                post(warp_approve_device),
            )
            .route(
                "/bff/v1/warp/devices/{id}/suspend",
                post(warp_suspend_device),
            )
            .route("/bff/v1/warp/devices/{id}", delete(warp_delete_device))
            .route("/bff/v1/warp/devices/{id}/tags", post(warp_add_device_tag))
            .route(
                "/bff/v1/warp/devices/{id}/tags/{tag}",
                delete(warp_remove_device_tag),
            )
            .route(
                "/bff/v1/warp/devices/{id}/labels",
                post(warp_set_device_label),
            )
            .route(
                "/bff/v1/warp/devices/{id}/labels/{key}",
                delete(warp_delete_device_label),
            )
            .route(
                "/bff/v1/warp/devices/{id}/exit-node",
                post(warp_set_exit_node),
            )
            .route(
                "/bff/v1/warp/devices/{id}/consent",
                post(warp_set_send_consent),
            )
            // Routes
            .route("/bff/v1/warp/routes/subnet", post(warp_add_subnet_route))
            .route(
                "/bff/v1/warp/routes/subnet/{id}",
                delete(warp_delete_subnet_route),
            )
            .route(
                "/bff/v1/warp/routes/hostname",
                post(warp_add_hostname_route),
            )
            .route(
                "/bff/v1/warp/routes/hostname/{id}",
                delete(warp_delete_hostname_route),
            )
            // Expose: Tunnels, Proxy Rules, Serves, SSH, Transfers
            .route("/bff/v1/warp/tunnels", post(warp_create_tunnel))
            .route("/bff/v1/warp/tunnels/stop", post(warp_stop_tunnel))
            .route("/bff/v1/warp/tunnels/{id}", delete(warp_delete_tunnel))
            .route("/bff/v1/warp/tunnels/rules", post(warp_add_tunnel_rule))
            .route(
                "/bff/v1/warp/tunnels/rules/{id}",
                delete(warp_delete_tunnel_rule),
            )
            .route("/bff/v1/warp/serves", post(warp_create_serve))
            .route("/bff/v1/warp/serves/stop", post(warp_stop_serve))
            .route("/bff/v1/warp/serves/{id}", delete(warp_delete_serve))
            .route("/bff/v1/warp/ssh/kill", post(warp_kill_ssh))
            .route("/bff/v1/warp/ssh/{id}/recording", get(warp_ssh_recording))
            .route("/bff/v1/warp/ssh/policies", post(warp_add_ssh_policy))
            .route(
                "/bff/v1/warp/ssh/policies/{id}",
                delete(warp_delete_ssh_policy),
            )
            .route("/bff/v1/warp/transfers/accept", post(warp_accept_transfer))
            .route("/bff/v1/warp/transfers/reject", post(warp_reject_transfer))
            // Edges, Domains, Internal CA, Relays
            .route("/bff/v1/warp/edges", post(warp_create_edge))
            .route("/bff/v1/warp/edges/{id}/token", post(warp_mint_edge_token))
            .route("/bff/v1/warp/edges/{id}", delete(warp_delete_edge))
            .route("/bff/v1/warp/domains", post(warp_add_domain))
            .route("/bff/v1/warp/domains/{id}", delete(warp_delete_domain))
            .route("/bff/v1/warp/ca/rotate", post(warp_rotate_ca))
            .route("/bff/v1/warp/relays", post(warp_create_relay))
            .route(
                "/bff/v1/warp/relays/{id}/token",
                post(warp_mint_relay_token),
            )
            .route("/bff/v1/warp/relays/{id}", delete(warp_delete_relay))
            // Security: Policies, Simulator, Posture, Tags, Node Groups
            .route("/bff/v1/warp/policies", post(warp_add_policy))
            .route("/bff/v1/warp/policies/{id}", delete(warp_delete_policy))
            .route("/bff/v1/warp/policies/simulate", post(warp_simulate_policy))
            .route("/bff/v1/warp/posture", post(warp_add_posture))
            .route("/bff/v1/warp/posture/{id}", delete(warp_delete_posture))
            .route(
                "/bff/v1/warp/posture/enforcement",
                post(warp_set_posture_enforcement),
            )
            .route("/bff/v1/warp/posture/recheck", post(warp_recheck_posture))
            .route("/bff/v1/warp/tags", post(warp_add_tag))
            .route("/bff/v1/warp/tags/{id}", delete(warp_delete_tag))
            .route("/bff/v1/warp/groups", post(warp_add_group))
            .route("/bff/v1/warp/groups/{id}", delete(warp_delete_group))
            // Admin: Users, Roles, API Keys, Ops & Audit
            .route("/bff/v1/warp/users", post(warp_invite_user))
            .route("/bff/v1/warp/users/{id}/role", post(warp_set_user_role))
            .route("/bff/v1/warp/users/{id}", delete(warp_delete_user))
            .route("/bff/v1/warp/roles", post(warp_add_role))
            .route("/bff/v1/warp/roles/{id}", delete(warp_delete_role))
            .route("/bff/v1/warp/api-keys", post(warp_create_api_key))
            .route(
                "/bff/v1/warp/api-keys/{id}/revoke",
                post(warp_revoke_api_key),
            )
            .route("/bff/v1/warp/ops/migrate", post(warp_run_migrations))
            .route("/bff/v1/warp/ops/gen-key", post(warp_generate_keys))
            .route("/bff/v1/warp/audit/verify", post(warp_verify_audit))
            // Direct P2P Mesh
            .route("/bff/v1/warp/p2p", post(warp_create_p2p))
            .route("/bff/v1/warp/p2p/join", post(warp_join_p2p))
            .route("/bff/v1/warp/p2p/{name}/invite", post(warp_mint_p2p_invite))
            .route("/bff/v1/warp/p2p/{name}/accept", post(warp_accept_p2p))
            .route("/bff/v1/warp/p2p/{name}/deny", post(warp_deny_p2p))
            .route("/bff/v1/warp/p2p/{name}/kick", post(warp_kick_p2p))
            .route("/bff/v1/warp/p2p/{name}/firewall", post(warp_add_p2p_fw))
            .route(
                "/bff/v1/warp/p2p/{name}/firewall/remove",
                post(warp_remove_p2p_fw),
            )
            .route("/bff/v1/warp/p2p/{name}/upgrade", post(warp_upgrade_p2p))
            .route("/bff/v1/warp/p2p/{name}/leave", post(warp_leave_p2p))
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
            Ok(action_ok("SSH key removed"))
        }))
    }
}

fn action_ok(msg: impl Into<String>) -> ActionResult {
    ActionResult {
        ok: true,
        message: msg.into(),
        redirect: None,
    }
}

fn text_download(content: String, filename: &str, content_type: &'static str) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type.to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        content,
    )
        .into_response()
}

// --- Route Handlers ---

async fn warp_snapshot(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<WarpSnapshot>> {
    let _ = state.host.require_admin(&headers, "warp")?;
    Ok(Json(state.backend.snapshot().await?))
}

async fn warp_export_snapshot(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Response> {
    let _ = state.host.require_admin(&headers, "warp")?;
    let snap = state.backend.snapshot().await?;
    let body = serde_json::to_string_pretty(&snap)
        .map_err(|e| BffError::internal(format!("serialize error: {e}")))?;
    Ok(text_download(
        body,
        "warp-snapshot.json",
        "application/json; charset=utf-8",
    ))
}

async fn warp_export_hosts(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Response> {
    let _ = state.host.require_admin(&headers, "warp")?;
    let snap = state.backend.snapshot().await?;
    Ok(text_download(
        build_hosts_export(&snap),
        "warp-hosts.txt",
        "text/plain; charset=utf-8",
    ))
}

async fn warp_export_ssh(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Response> {
    let _ = state.host.require_admin(&headers, "warp")?;
    let snap = state.backend.snapshot().await?;
    Ok(text_download(
        build_ssh_export(&snap),
        "warp-ssh-config",
        "text/plain; charset=utf-8",
    ))
}

async fn warp_create_org(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateOrgReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_org(&req).await?))
}

async fn warp_delete_org(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_org(&id).await?))
}

async fn warp_create_network(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateNetworkReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_network(&req).await?))
}

async fn warp_delete_network(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_network(&id).await?))
}

async fn warp_mint_enroll_token(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<MintEnrollTokenReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.mint_enroll_token(&req).await?))
}

async fn warp_revoke_enroll_token(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(hash): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.revoke_enroll_token(&hash).await?))
}

async fn warp_mint_service_token(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<MintServiceTokenReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.mint_service_token(&req).await?))
}

async fn warp_approve_device(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.approve_device(&id).await?))
}

async fn warp_suspend_device(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.suspend_device(&id).await?))
}

async fn warp_delete_device(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_device(&id).await?))
}

async fn warp_add_device_tag(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DeviceTagReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_device_tag(&id, &req.tag).await?))
}

async fn warp_remove_device_tag(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath((id, tag)): AxumPath<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.remove_device_tag(&id, &tag).await?))
}

async fn warp_set_device_label(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DeviceLabelReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state
            .backend
            .set_device_label(&id, &req.key, &req.value)
            .await?,
    ))
}

async fn warp_delete_device_label(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath((id, key)): AxumPath<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_device_label(&id, &key).await?))
}

async fn warp_set_exit_node(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DeviceExitNodeReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.set_exit_node(&id, req.enabled).await?))
}

async fn warp_set_send_consent(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<DeviceConsentReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.set_send_consent(&id, &req.mode).await?))
}

async fn warp_add_subnet_route(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddSubnetRouteReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_subnet_route(&req).await?))
}

async fn warp_delete_subnet_route(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_subnet_route(&id).await?))
}

async fn warp_add_hostname_route(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddHostnameRouteReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_hostname_route(&req).await?))
}

async fn warp_delete_hostname_route(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_hostname_route(&id).await?))
}

async fn warp_create_tunnel(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateTunnelReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_tunnel(&req).await?))
}

async fn warp_stop_tunnel(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<StopTunnelReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.stop_tunnel(&req).await?))
}

async fn warp_delete_tunnel(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_tunnel(&id).await?))
}

async fn warp_add_tunnel_rule(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddTunnelRuleReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_tunnel_rule(&req).await?))
}

async fn warp_delete_tunnel_rule(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_tunnel_rule(&id).await?))
}

async fn warp_create_serve(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateServeReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_serve(&req).await?))
}

async fn warp_stop_serve(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<StopServeReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.stop_serve(&req).await?))
}

async fn warp_delete_serve(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_serve(&id).await?))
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

async fn warp_add_ssh_policy(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddSshPolicyReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_ssh_policy(&req).await?))
}

async fn warp_delete_ssh_policy(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_ssh_policy(&id).await?))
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

async fn warp_create_edge(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateEdgeReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_edge(&req).await?))
}

async fn warp_mint_edge_token(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MintTtlReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state.backend.mint_edge_token(&id, req.ttl_minutes).await?,
    ))
}

async fn warp_delete_edge(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_edge(&id).await?))
}

async fn warp_add_domain(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddDomainReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_domain(&req).await?))
}

async fn warp_delete_domain(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_domain(&id).await?))
}

async fn warp_rotate_ca(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<RotateCaReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.rotate_internal_ca(&req.org).await?))
}

async fn warp_create_relay(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateRelayReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_relay(&req).await?))
}

async fn warp_mint_relay_token(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MintTtlReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state.backend.mint_relay_token(&id, req.ttl_minutes).await?,
    ))
}

async fn warp_delete_relay(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_relay(&id).await?))
}

async fn warp_add_policy(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddPolicyRuleReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_policy_rule(&req).await?))
}

async fn warp_delete_policy(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_policy_rule(&id).await?))
}

async fn warp_simulate_policy(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<SimulatePolicyReq>,
) -> BffResult<Json<PolicySimResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    let snap = state.backend.snapshot().await?;
    Ok(Json(simulate_policy(
        &snap,
        &req.src,
        &req.dst,
        &req.protocol,
        req.port,
    )))
}

async fn warp_add_posture(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddPostureDefReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_posture_definition(&req).await?))
}

async fn warp_delete_posture(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_posture_definition(&id).await?))
}

async fn warp_set_posture_enforcement(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<SetPostureEnforcementReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state.backend.set_posture_enforcement(&req.mode).await?,
    ))
}

async fn warp_recheck_posture(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PostureRecheckReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.recheck_posture(&req).await?))
}

async fn warp_add_tag(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddTagDefReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_tag_definition(&req).await?))
}

async fn warp_delete_tag(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_tag_definition(&id).await?))
}

async fn warp_add_group(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddNodeGroupReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_node_group(&req).await?))
}

async fn warp_delete_group(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_node_group(&id).await?))
}

async fn warp_invite_user(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<InviteUserReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.invite_user(&req).await?))
}

async fn warp_set_user_role(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SetUserRoleReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.set_user_role(&id, &req.role).await?))
}

async fn warp_delete_user(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_user(&id).await?))
}

async fn warp_add_role(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddRoleReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.add_role(&req).await?))
}

async fn warp_delete_role(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.delete_role(&id).await?))
}

async fn warp_create_api_key(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateApiKeyReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_api_key(&req).await?))
}

async fn warp_revoke_api_key(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.revoke_api_key(&id).await?))
}

async fn warp_run_migrations(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<MigrationResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.run_migrations().await?))
}

async fn warp_generate_keys(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.generate_keys().await?))
}

async fn warp_verify_audit(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    req: Option<Json<VerifyAuditReq>>,
) -> BffResult<Json<AuditVerifyResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    let org = req.and_then(|Json(r)| r.org);
    Ok(Json(state.backend.verify_audit(org.as_deref()).await?))
}

async fn warp_create_p2p(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateP2pMeshReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.create_p2p_mesh(&req).await?))
}

async fn warp_join_p2p(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    Json(req): Json<JoinP2pMeshReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.join_p2p_mesh(&req).await?))
}

async fn warp_mint_p2p_invite(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<MintP2pInviteReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.mint_p2p_invite(&name, &req).await?))
}

async fn warp_accept_p2p(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<P2pPeerActionReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state
            .backend
            .accept_p2p_request(&name, &req.peer_id)
            .await?,
    ))
}

async fn warp_deny_p2p(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<P2pPeerActionReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state.backend.deny_p2p_request(&name, &req.peer_id).await?,
    ))
}

async fn warp_kick_p2p(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<P2pPeerActionReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state.backend.kick_p2p_peer(&name, &req.peer_id).await?,
    ))
}

async fn warp_add_p2p_fw(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<AddP2pFirewallRuleReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state.backend.add_p2p_firewall_rule(&name, &req).await?,
    ))
}

async fn warp_remove_p2p_fw(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<RemoveP2pFirewallRuleReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state
            .backend
            .remove_p2p_firewall_rule(&name, req.index)
            .await?,
    ))
}

async fn warp_upgrade_p2p(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<UpgradeP2pReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(
        state
            .backend
            .upgrade_p2p_to_managed(&name, &req.target_network_id)
            .await?,
    ))
}

async fn warp_leave_p2p(
    State(state): State<Arc<WarpRouteState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "warp")?;
    Ok(Json(state.backend.leave_p2p_mesh(&name).await?))
}

// --- Backend Implementation ---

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
    state_dir: Option<PathBuf>,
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
        state_dir: Option<PathBuf>,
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
            state_dir,
            cache,
        }
    }

    async fn run_warp_admin_raw(&self, args: &[String]) -> BffResult<(bool, String, String)> {
        let mut cmd = Command::new(&self.warp_bin);
        cmd.arg("admin");
        if let Some(db_url) = &self.database_url {
            cmd.arg("--database-url").arg(db_url);
        } else if let Some(db_path) = &self.sqlite_path {
            cmd.arg("--database-url")
                .arg(format!("sqlite://{}?mode=rwc", db_path.display()));
        }
        if let Some(cfg_path) = &self.server_config {
            cmd.arg("--config").arg(cfg_path);
        }
        cmd.arg("--json");
        cmd.args(args);
        let out = cmd
            .output()
            .await
            .map_err(|e| BffError::upstream(format!("failed to invoke warp admin: {e}")))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        Ok((out.status.success(), stdout, stderr))
    }

    async fn run_warp_admin_cmd(&self, args: &[String]) -> BffResult<String> {
        let (ok, stdout, stderr) = self.run_warp_admin_raw(args).await?;
        if !ok {
            let msg = if stderr.trim().is_empty() {
                stdout.trim().to_owned()
            } else {
                stderr.trim().to_owned()
            };
            return Err(BffError::upstream(format!("warp admin failed: {msg}")));
        }
        Ok(stdout)
    }

    async fn run_warp_admin_json(&self, args: &[String]) -> BffResult<serde_json::Value> {
        let stdout = self.run_warp_admin_cmd(args).await?;
        serde_json::from_str(&stdout)
            .map_err(|e| BffError::upstream(format!("invalid warp admin JSON: {e}")))
    }

    async fn run_warp_client_cmd(&self, args: &[String]) -> BffResult<String> {
        let mut cmd = Command::new(&self.warp_bin);
        if let Some(dir) = &self.state_dir {
            cmd.arg("--state-dir").arg(dir);
        }
        cmd.args(args);
        let out = cmd
            .output()
            .await
            .map_err(|e| BffError::upstream(format!("failed to invoke warp: {e}")))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if !out.status.success() {
            let msg = if stderr.trim().is_empty() {
                stdout.trim().to_owned()
            } else {
                stderr.trim().to_owned()
            };
            return Err(BffError::upstream(format!("warp failed: {msg}")));
        }
        Ok(stdout)
    }

    async fn read_local_direct_meshes(&self) -> Vec<DirectMesh> {
        let args = vec![
            "status".to_owned(),
            "--peers".to_owned(),
            "--json".to_owned(),
        ];
        let Ok(stdout) = self.run_warp_client_cmd(&args).await else {
            return Vec::new();
        };
        let Ok(status) = serde_json::from_str::<serde_json::Value>(&stdout) else {
            return Vec::new();
        };
        let Some(nets) = status.get("networks").and_then(|v| v.as_array()) else {
            return Vec::new();
        };
        let top_mode = status
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let direct_nets: Vec<&serde_json::Value> = nets
            .iter()
            .filter(|n| {
                n.get("mode")
                    .and_then(|v| v.as_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_else(|| top_mode.clone())
                    == "direct"
            })
            .collect();
        if direct_nets.is_empty() {
            return Vec::new();
        }

        let fw_rules = self
            .run_warp_client_cmd(&["firewall".to_owned(), "show".to_owned()])
            .await
            .map(|s| parse_direct_firewall(&s))
            .unwrap_or_default();

        let local_ep = status
            .get("endpoint_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let dp_up = status
            .get("data_plane_up")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let top_peers = status.get("peers").and_then(|v| v.as_array());

        let mut out = Vec::with_capacity(direct_nets.len());
        for n in direct_nets {
            let name = n
                .get("network_name")
                .or_else(|| n.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("direct")
                .to_owned();
            let pending = if let Ok(safe) = assert_id(&name, "mesh name") {
                self.run_warp_client_cmd(&["requests".to_owned(), "--".to_owned(), safe])
                    .await
                    .map(|s| parse_direct_requests(&s))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let peers_arr = n
                .get("peers")
                .and_then(|v| v.as_array())
                .or(top_peers)
                .cloned()
                .unwrap_or_default();
            let peers = peers_arr
                .into_iter()
                .map(|p| DirectPeer {
                    endpoint_id: p
                        .get("endpoint_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    hostname: p
                        .get("hostname")
                        .and_then(|v| v.as_str())
                        .unwrap_or("peer")
                        .to_owned(),
                    ip: p
                        .get("ip")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    role: "member".to_owned(),
                    online: p.get("online").and_then(|v| v.as_bool()).unwrap_or(false),
                    path: p
                        .get("path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_owned(),
                    latency_ms: p.get("latency_ms").and_then(|v| v.as_f64()),
                    last_seen: String::new(),
                    keep_alive: p
                        .get("keep_alive")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
                .collect();
            out.push(DirectMesh {
                id: n
                    .get("network_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&name)
                    .to_owned(),
                name,
                cidr: n
                    .get("cidr")
                    .and_then(|v| v.as_str())
                    .unwrap_or("10.88.0.0/24")
                    .to_owned(),
                role: if n.get("role").and_then(|v| v.as_str()) == Some("coordinator") {
                    "coordinator".to_owned()
                } else {
                    "member".to_owned()
                },
                open_join: false,
                local_ip: n
                    .get("ip")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                local_endpoint_id: local_ep.clone(),
                data_plane_up: dp_up,
                peers,
                pending_requests: pending,
                invites: Vec::new(),
                firewall_rules: fw_rules.clone(),
                created_at: String::new(),
            });
        }
        out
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

        if snap.direct_meshes.is_empty() {
            snap.direct_meshes = self.read_local_direct_meshes().await;
        }

        if snap.ops.control_url.is_empty() {
            snap.ops.control_url = self.control_url.clone();
        }
        if snap.ops.edge_domain.is_empty() {
            snap.ops.edge_domain = self.edge_domain.clone();
        }
        if snap.ops.posture_enforcement.is_empty() {
            snap.ops.posture_enforcement = "monitor".to_owned();
        }
        if snap.ops.last_audit_events == 0 {
            snap.ops.last_audit_events = snap.audit_logs.len() as u64;
            snap.ops.last_audit_ok = true;
        }
        snap.ops.readyz = readyz;

        self.cache.put_json(KEY, &snap).await;
        Ok(snap)
    }

    // --- Organizations & Networks ---

    pub async fn create_org(&self, req: &CreateOrgReq) -> BffResult<ActionResult> {
        let name = assert_safe_text(&req.name, "organization name", false)?;
        let slug = assert_org_slug(&req.slug)?;
        let args = vec![
            "org".to_owned(),
            "create".to_owned(),
            "--name".to_owned(),
            name,
            "--slug".to_owned(),
            slug.clone(),
            format!("--quick-enroll={}", req.quick_enroll),
        ];
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Created organization {slug}")))
    }

    pub async fn delete_org(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "organization")?;
        self.run_warp_admin_cmd(&[
            "org".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Deleted organization {clean}")))
    }

    pub async fn create_network(&self, req: &CreateNetworkReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_net_name(&req.name, "network name")?;
        let cidr = assert_cidr(&req.cidr)?;
        let mtu = assert_range(req.mtu, 576, 9000, "MTU")?;
        let action = if req.default_action.eq_ignore_ascii_case("deny") {
            "deny"
        } else {
            "allow"
        };
        let args = vec![
            "network".to_owned(),
            "create".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--cidr".to_owned(),
            cidr.clone(),
            "--mtu".to_owned(),
            mtu.to_string(),
            "--default-action".to_owned(),
            action.to_owned(),
        ];
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Created managed mesh {name} ({cidr})")))
    }

    pub async fn delete_network(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "network ID")?;
        self.run_warp_admin_cmd(&[
            "network".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted managed network"))
    }

    // --- Enrollment & Service Tokens ---

    /// Mints an enrollment token via `warp admin --json token create`.
    pub async fn mint_enroll_token(&self, req: &MintEnrollTokenReq) -> BffResult<MintedWarpToken> {
        let net_id = assert_id(&req.network_id, "network ID")?;
        let ttl_minutes = assert_range((req.ttl_seconds / 60).max(1), 1, 525_600, "TTL minutes")?;
        let mut args = vec![
            "token".to_owned(),
            "create".to_owned(),
            "--network".to_owned(),
            net_id,
            "--ttl-minutes".to_owned(),
            ttl_minutes.to_string(),
        ];
        for tag in &req.tags {
            let clean_tag = assert_tag(tag, "tag")?;
            args.push("--tag".to_owned());
            args.push(clean_tag);
        }
        let val = self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        let token = val
            .get("token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let command = build_enroll_command(&self.control_url, &token);
        Ok(MintedWarpToken {
            kind: "enrollment_token".to_owned(),
            label: "Enrollment token".to_owned(),
            token,
            command,
            control_url: Some(self.control_url.clone()),
            relay_url: None,
            edge_url: None,
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            details: BTreeMap::new(),
        })
    }

    pub async fn revoke_enroll_token(&self, hash: &str) -> BffResult<ActionResult> {
        let clean = assert_id(hash, "token hash")?;
        self.run_warp_admin_cmd(&[
            "token".to_owned(),
            "revoke".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Revoked enrollment token"))
    }

    /// Mints a relay, edge, or auth token via `warp admin --json`.
    pub async fn mint_service_token(
        &self,
        req: &MintServiceTokenReq,
    ) -> BffResult<MintedWarpToken> {
        let ttl_secs = req.ttl_seconds.unwrap_or(3600);
        let ttl_minutes = assert_range((ttl_secs / 60).max(1), 1, 525_600, "TTL minutes")?;
        let (args, real_relay, real_edge, domain_used, region_used) = match req.kind.as_str() {
            "relay" => {
                let relay_url = req.url.clone().unwrap_or_else(|| self.control_url.clone());
                let region = req
                    .region
                    .clone()
                    .unwrap_or_else(|| "eu-central".to_owned());
                let a = if is_uuid_like(&req.name) {
                    vec![
                        "relay".to_owned(),
                        "token".to_owned(),
                        "--ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                        "--".to_owned(),
                        assert_id(&req.name, "relay ID")?,
                    ]
                } else {
                    vec![
                        "relay".to_owned(),
                        "create".to_owned(),
                        "--name".to_owned(),
                        assert_edge_name(&req.name, "relay name")?,
                        "--url".to_owned(),
                        assert_https_url(&relay_url, "relay URL")?,
                        "--region".to_owned(),
                        assert_token(&region, "region")?,
                        "--token-ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                    ]
                };
                (a, Some(relay_url), None, self.edge_domain.clone(), region)
            }
            "edge" => {
                let edge_url = req
                    .url
                    .clone()
                    .unwrap_or_else(|| format!("https://{}", self.edge_domain));
                let region = req
                    .region
                    .clone()
                    .unwrap_or_else(|| "eu-central".to_owned());
                let a = if is_uuid_like(&req.name) {
                    vec![
                        "edge".to_owned(),
                        "token".to_owned(),
                        "--ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                        "--".to_owned(),
                        assert_id(&req.name, "edge ID")?,
                    ]
                } else {
                    vec![
                        "edge".to_owned(),
                        "create".to_owned(),
                        "--org".to_owned(),
                        "default".to_owned(),
                        "--name".to_owned(),
                        assert_edge_name(&req.name, "edge name")?,
                        "--domain".to_owned(),
                        assert_domain(&self.edge_domain, "edge domain")?,
                        "--region".to_owned(),
                        assert_token(&region, "region")?,
                        "--token-ttl-minutes".to_owned(),
                        ttl_minutes.to_string(),
                    ]
                };
                (a, None, Some(edge_url), self.edge_domain.clone(), region)
            }
            _ => (
                vec![
                    "token".to_owned(),
                    "create".to_owned(),
                    "--network".to_owned(),
                    assert_id(&req.name, "network ID")?,
                    "--ttl-minutes".to_owned(),
                    ttl_minutes.to_string(),
                ],
                None,
                None,
                self.edge_domain.clone(),
                "eu-central".to_owned(),
            ),
        };
        let val = self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        let token = val
            .get("token")
            .or_else(|| val.get("registration_token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let command = match req.kind.as_str() {
            "relay" => build_relay_run_command(
                &self.control_url,
                &token,
                real_relay.as_deref().unwrap_or(&self.control_url),
                &region_used,
            ),
            "edge" => build_edge_register_command(&self.control_url, &token, &domain_used),
            _ => build_enroll_command(&self.control_url, &token),
        };
        Ok(MintedWarpToken {
            kind: req.kind.clone(),
            label: format!("{} token", req.kind),
            token,
            command,
            control_url: Some(self.control_url.clone()),
            relay_url: real_relay,
            edge_url: real_edge,
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            details: BTreeMap::new(),
        })
    }

    // --- Devices ---

    pub async fn approve_device(&self, endpoint_id: &str) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "approve".to_owned(),
            "--".to_owned(),
            ep,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Device approved"))
    }

    pub async fn suspend_device(&self, endpoint_id: &str) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "suspend".to_owned(),
            "--".to_owned(),
            ep,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Device suspended"))
    }

    pub async fn delete_device(&self, endpoint_id: &str) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            ep,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Device deleted"))
    }

    pub async fn add_device_tag(&self, endpoint_id: &str, tag: &str) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        let t = assert_tag(tag, "tag")?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "tag-add".to_owned(),
            "--".to_owned(),
            ep,
            t.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added tag:{t}")))
    }

    pub async fn remove_device_tag(&self, endpoint_id: &str, tag: &str) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        let t = assert_tag(tag, "tag")?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "tag-remove".to_owned(),
            "--".to_owned(),
            ep,
            t.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Removed tag:{t}")))
    }

    pub async fn set_device_label(
        &self,
        endpoint_id: &str,
        key: &str,
        value: &str,
    ) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        let k = assert_label_key(key)?;
        let v = assert_safe_text(value, "label value", false)?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "label-set".to_owned(),
            "--".to_owned(),
            ep,
            k.clone(),
            v,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Updated label {k}")))
    }

    pub async fn delete_device_label(
        &self,
        endpoint_id: &str,
        key: &str,
    ) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        let k = assert_label_key(key)?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "label-delete".to_owned(),
            "--".to_owned(),
            ep,
            k.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Deleted label {k}")))
    }

    pub async fn set_exit_node(&self, endpoint_id: &str, enabled: bool) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "exit-node".to_owned(),
            format!("--enabled={enabled}"),
            "--".to_owned(),
            ep,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(if enabled {
            "Exit node enabled"
        } else {
            "Exit node disabled"
        }))
    }

    pub async fn set_send_consent(&self, endpoint_id: &str, mode: &str) -> BffResult<ActionResult> {
        let ep = assert_id(endpoint_id, "endpoint ID")?;
        let clean = match mode.trim() {
            "auto_accept" => "auto_accept",
            "deny" => "deny",
            _ => "prompt",
        };
        self.run_warp_admin_cmd(&[
            "device".to_owned(),
            "send-consent".to_owned(),
            "--mode".to_owned(),
            clean.to_owned(),
            "--".to_owned(),
            ep,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Send consent set to {clean}")))
    }

    // --- Routes ---

    pub async fn add_subnet_route(&self, req: &AddSubnetRouteReq) -> BffResult<ActionResult> {
        let net = assert_id(&req.network_id, "network ID")?;
        let ep = assert_id(&req.endpoint_id, "endpoint ID")?;
        let cidr = assert_cidr(&req.cidr)?;
        let desc = assert_safe_text(&req.description, "description", true)?;
        let args = vec![
            "route".to_owned(),
            "subnet-add".to_owned(),
            "--network".to_owned(),
            net,
            "--endpoint".to_owned(),
            ep,
            "--cidr".to_owned(),
            cidr.clone(),
            "--description".to_owned(),
            desc,
        ];
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added subnet route {cidr}")))
    }

    pub async fn delete_subnet_route(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "route ID")?;
        self.run_warp_admin_cmd(&[
            "route".to_owned(),
            "subnet-delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted subnet route"))
    }

    pub async fn add_hostname_route(&self, req: &AddHostnameRouteReq) -> BffResult<ActionResult> {
        let net = assert_id(&req.network_id, "network ID")?;
        let ep = assert_id(&req.endpoint_id, "endpoint ID")?;
        let host = assert_host(&req.hostname, "hostname")?;
        let ip = assert_ip(&req.target_ip, "target IP")?;
        let args = vec![
            "route".to_owned(),
            "hostname-add".to_owned(),
            "--network".to_owned(),
            net,
            "--endpoint".to_owned(),
            ep,
            "--hostname".to_owned(),
            host.clone(),
            "--target-ip".to_owned(),
            ip,
        ];
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added hostname route {host}")))
    }

    pub async fn delete_hostname_route(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "route ID")?;
        self.run_warp_admin_cmd(&[
            "route".to_owned(),
            "hostname-delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted hostname route"))
    }

    // --- Expose: Tunnels, Rules, Serves, SSH, Transfers ---

    pub async fn create_tunnel(&self, req: &CreateTunnelReq) -> BffResult<ActionResult> {
        let ep = assert_id(&req.endpoint_id, "endpoint ID")?;
        let port = assert_range(req.local_port, 1, 65535, "local port")?;
        let proto = if req.protocol.eq_ignore_ascii_case("tcp") {
            "tcp"
        } else {
            "https"
        };
        let sub = assert_edge_name(&req.subdomain, "subdomain")?;
        let dom = assert_domain(&self.edge_domain, "edge domain")?;
        let mut args = vec![
            "tunnel".to_owned(),
            "create".to_owned(),
            "--endpoint".to_owned(),
            ep,
            "--local-port".to_owned(),
            port.to_string(),
            "--protocol".to_owned(),
            proto.to_owned(),
            "--subdomain".to_owned(),
            sub.clone(),
            "--domain".to_owned(),
            dom.clone(),
        ];
        if let Some(edge) = req.edge_id.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--edge".to_owned());
            args.push(assert_id(edge, "edge ID")?);
        }
        if let Some(user) = req
            .basic_auth_user
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            args.push("--basic-auth-user".to_owned());
            args.push(assert_token(user, "basic auth user")?);
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Opened tunnel {sub}.{dom}")))
    }

    pub async fn delete_tunnel(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "tunnel ID")?;
        self.run_warp_admin_cmd(&[
            "tunnel".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Stopped public tunnel"))
    }

    pub async fn stop_tunnel(&self, req: &StopTunnelReq) -> BffResult<ActionResult> {
        if self.service_secret.get().is_some() {
            self.signed_admin_post(
                "/internal/v1/tunnels/stop",
                &serde_json::json!({ "tunnel_id": req.tunnel_id }),
            )
            .await?;
            self.cache.invalidate("warp:snapshot").await;
            return Ok(action_ok(format!("tunnel {} stopped", req.tunnel_id)));
        }
        self.delete_tunnel(&req.tunnel_id).await
    }

    pub async fn add_tunnel_rule(&self, req: &AddTunnelRuleReq) -> BffResult<ActionResult> {
        let tun = assert_id(&req.tunnel_id, "tunnel ID")?;
        let kind = if req.kind.eq_ignore_ascii_case("port") {
            "port"
        } else {
            "path"
        };
        let pattern = assert_safe_text(&req.match_pattern, "match pattern", false)?;
        let port = assert_range(req.target_port, 1, 65535, "target port")?;
        let mut args = vec![
            "tunnel".to_owned(),
            "rule-add".to_owned(),
            "--tunnel".to_owned(),
            tun,
            "--kind".to_owned(),
            kind.to_owned(),
            "--match".to_owned(),
            pattern.clone(),
            "--target-port".to_owned(),
            port.to_string(),
        ];
        if req.strip_prefix {
            args.push("--strip-prefix".to_owned());
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added proxy rule {pattern}")))
    }

    pub async fn delete_tunnel_rule(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "tunnel rule ID")?;
        self.run_warp_admin_cmd(&[
            "tunnel".to_owned(),
            "rule-delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted proxy routing rule"))
    }

    pub async fn create_serve(&self, req: &CreateServeReq) -> BffResult<ActionResult> {
        let ep = assert_id(&req.endpoint_id, "endpoint ID")?;
        let port = assert_range(req.local_port, 1, 65535, "local port")?;
        let proto = if req.protocol.eq_ignore_ascii_case("tcp") {
            "tcp"
        } else {
            "https"
        };
        let host = assert_host(&req.internal_hostname, "hostname")?;
        let access = match req.access_mode.trim() {
            "all_peers" => "all_peers",
            "machines" => "machines",
            _ => "tags",
        };
        let mut args = vec![
            "serve".to_owned(),
            "create".to_owned(),
            "--endpoint".to_owned(),
            ep,
            "--local-port".to_owned(),
            port.to_string(),
            "--protocol".to_owned(),
            proto.to_owned(),
            "--hostname".to_owned(),
            host.clone(),
            "--access-mode".to_owned(),
            access.to_owned(),
        ];
        for tag in &req.allowed_tags {
            args.push("--allowed-tag".to_owned());
            args.push(assert_tag(tag, "allowed tag")?);
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Shared private service {host}")))
    }

    pub async fn delete_serve(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "serve ID")?;
        self.run_warp_admin_cmd(&[
            "serve".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Stopped private serve"))
    }

    pub async fn stop_serve(&self, req: &StopServeReq) -> BffResult<ActionResult> {
        if self.service_secret.get().is_some() {
            self.signed_admin_post(
                "/internal/v1/serves/stop",
                &serde_json::json!({ "serve_id": req.serve_id }),
            )
            .await?;
            self.cache.invalidate("warp:snapshot").await;
            return Ok(action_ok(format!("serve {} stopped", req.serve_id)));
        }
        self.delete_serve(&req.serve_id).await
    }

    pub async fn kill_ssh(&self, req: &KillSshReq) -> BffResult<ActionResult> {
        if self.service_secret.get().is_some() {
            let body = serde_json::json!({
                "session_id": req.session_id,
                "reason": req.reason.as_deref().unwrap_or("terminated by admin"),
            });
            self.signed_admin_post("/internal/v1/ssh/kill-session", &body)
                .await?;
            self.cache.invalidate("warp:snapshot").await;
            return Ok(action_ok(format!(
                "SSH session {} terminated",
                req.session_id
            )));
        }
        let clean = assert_id(&req.session_id, "session ID")?;
        self.run_warp_admin_cmd(&[
            "ssh".to_owned(),
            "kill".to_owned(),
            "--".to_owned(),
            clean.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("SSH session {clean} terminated")))
    }

    pub async fn add_ssh_policy(&self, req: &AddSshPolicyReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_safe_text(&req.name, "policy name", false)?;
        let src = assert_selector(&req.src, "source selector")?;
        let dst = assert_selector(&req.dst, "destination selector")?;
        let action = if req.action.eq_ignore_ascii_case("deny") {
            "deny"
        } else {
            "allow"
        };
        let mut args = vec![
            "ssh".to_owned(),
            "policy-add".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--src".to_owned(),
            src,
            "--dst".to_owned(),
            dst,
            "--action".to_owned(),
            action.to_owned(),
        ];
        for user in &req.allowed_users {
            args.push("--user".to_owned());
            args.push(assert_token(user, "allowed user")?);
        }
        if req.record_session {
            args.push("--record".to_owned());
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added SSH policy {name}")))
    }

    pub async fn delete_ssh_policy(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "SSH policy ID")?;
        self.run_warp_admin_cmd(&[
            "ssh".to_owned(),
            "policy-delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted SSH policy"))
    }

    pub async fn accept_transfer(&self, req: &TransferActionReq) -> BffResult<ActionResult> {
        if self.service_secret.get().is_some() {
            self.signed_admin_post(
                "/internal/v1/transfers/accept",
                &serde_json::json!({ "transfer_id": req.transfer_id }),
            )
            .await?;
            self.cache.invalidate("warp:snapshot").await;
            return Ok(action_ok(format!("transfer {} accepted", req.transfer_id)));
        }
        let clean = assert_id(&req.transfer_id, "transfer ID")?;
        self.run_warp_admin_cmd(&[
            "transfer".to_owned(),
            "decide".to_owned(),
            "--decision".to_owned(),
            "accept".to_owned(),
            "--".to_owned(),
            clean.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("transfer {clean} accepted")))
    }

    pub async fn reject_transfer(&self, req: &TransferActionReq) -> BffResult<ActionResult> {
        if self.service_secret.get().is_some() {
            self.signed_admin_post(
                "/internal/v1/transfers/reject",
                &serde_json::json!({ "transfer_id": req.transfer_id }),
            )
            .await?;
            self.cache.invalidate("warp:snapshot").await;
            return Ok(action_ok(format!("transfer {} rejected", req.transfer_id)));
        }
        let clean = assert_id(&req.transfer_id, "transfer ID")?;
        self.run_warp_admin_cmd(&[
            "transfer".to_owned(),
            "decide".to_owned(),
            "--decision".to_owned(),
            "reject".to_owned(),
            "--".to_owned(),
            clean.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("transfer {clean} rejected")))
    }

    // --- Edges, Domains, Internal CA, Relays ---

    pub async fn create_edge(&self, req: &CreateEdgeReq) -> BffResult<MintedWarpToken> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_edge_name(&req.name, "edge name")?;
        let domain = assert_domain(&req.domain, "edge domain")?;
        let region = assert_token(&req.region, "region")?;
        let cap = assert_range(req.capacity_limit, 1, 100_000, "capacity limit")?;
        let ttl = assert_range(req.ttl_minutes, 1, 525_600, "TTL minutes")?;
        let args = vec![
            "edge".to_owned(),
            "create".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--domain".to_owned(),
            domain.clone(),
            "--region".to_owned(),
            region,
            "--capacity-limit".to_owned(),
            cap.to_string(),
            "--token-ttl-minutes".to_owned(),
            ttl.to_string(),
        ];
        let val = self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        let token = val
            .get("registration_token")
            .or_else(|| val.get("token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let edge_domain = val
            .get("edge")
            .and_then(|e| e.get("domain"))
            .and_then(|v| v.as_str())
            .unwrap_or(&domain);
        Ok(MintedWarpToken {
            kind: "edge_token".to_owned(),
            label: format!("Edge registration token for {name} (*.{edge_domain})"),
            command: build_edge_register_command(&self.control_url, &token, edge_domain),
            token,
            control_url: Some(self.control_url.clone()),
            relay_url: None,
            edge_url: Some(format!("https://{edge_domain}")),
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            details: BTreeMap::new(),
        })
    }

    pub async fn mint_edge_token(
        &self,
        edge_id: &str,
        ttl_minutes: u32,
    ) -> BffResult<MintedWarpToken> {
        let id = assert_id(edge_id, "edge ID")?;
        let ttl = assert_range(ttl_minutes, 1, 525_600, "TTL minutes")?;
        let args = vec![
            "edge".to_owned(),
            "token".to_owned(),
            "--ttl-minutes".to_owned(),
            ttl.to_string(),
            "--".to_owned(),
            id,
        ];
        let val = self.run_warp_admin_json(&args).await?;
        let token = val
            .get("token")
            .or_else(|| val.get("registration_token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        Ok(MintedWarpToken {
            kind: "edge_token".to_owned(),
            label: "Edge registration token".to_owned(),
            command: build_edge_register_command(&self.control_url, &token, &self.edge_domain),
            token,
            control_url: Some(self.control_url.clone()),
            relay_url: None,
            edge_url: Some(format!("https://{}", self.edge_domain)),
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            details: BTreeMap::new(),
        })
    }

    pub async fn delete_edge(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "edge ID")?;
        self.run_warp_admin_cmd(&[
            "edge".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted edge"))
    }

    pub async fn add_domain(&self, req: &AddDomainReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let dom = assert_domain(&req.domain, "domain")?;
        let mode = match req.tls_mode.trim() {
            "acme_http01" => "acme_http01",
            "internal_ca" => "internal_ca",
            _ => "wildcard_cert",
        };
        let mut args = vec![
            "domain".to_owned(),
            "add".to_owned(),
            "--org".to_owned(),
            org,
            "--domain".to_owned(),
            dom.clone(),
            "--tls-mode".to_owned(),
            mode.to_owned(),
        ];
        if let Some(edge) = req.edge_id.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--edge".to_owned());
            args.push(assert_id(edge, "edge ID")?);
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added custom domain {dom}")))
    }

    pub async fn delete_domain(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "domain ID")?;
        self.run_warp_admin_cmd(&[
            "domain".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted domain"))
    }

    pub async fn rotate_internal_ca(&self, org: &str) -> BffResult<ActionResult> {
        let clean = assert_id(org, "organization")?;
        let val = self
            .run_warp_admin_json(&[
                "ca".to_owned(),
                "rotate".to_owned(),
                "--org".to_owned(),
                clean,
            ])
            .await?;
        self.cache.invalidate("warp:snapshot").await;
        let fp = val
            .get("fingerprint")
            .and_then(|v| v.as_str())
            .unwrap_or("rotated");
        Ok(action_ok(format!("Rotated Internal CA ({fp})")))
    }

    pub async fn create_relay(&self, req: &CreateRelayReq) -> BffResult<MintedWarpToken> {
        let name = assert_edge_name(&req.name, "relay name")?;
        let url = assert_https_url(&req.url, "relay URL")?;
        let region = assert_token(&req.region, "region")?;
        let ttl = assert_range(req.ttl_minutes, 1, 525_600, "TTL minutes")?;
        let mut args = vec![
            "relay".to_owned(),
            "create".to_owned(),
            "--name".to_owned(),
            name.clone(),
            "--url".to_owned(),
            url.clone(),
            "--region".to_owned(),
            region.clone(),
            "--token-ttl-minutes".to_owned(),
            ttl.to_string(),
        ];
        if let Some(org) = req.org.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--org".to_owned());
            args.push(assert_id(org, "organization")?);
        }
        let val = self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        let token = val
            .get("registration_token")
            .or_else(|| val.get("token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        Ok(MintedWarpToken {
            kind: "relay_token".to_owned(),
            label: format!("Relay registration token for {name}"),
            command: build_relay_run_command(&self.control_url, &token, &url, &region),
            token,
            control_url: Some(self.control_url.clone()),
            relay_url: Some(url),
            edge_url: None,
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            details: BTreeMap::new(),
        })
    }

    pub async fn mint_relay_token(
        &self,
        relay_id: &str,
        ttl_minutes: u32,
    ) -> BffResult<MintedWarpToken> {
        let id = assert_id(relay_id, "relay ID")?;
        let ttl = assert_range(ttl_minutes, 1, 525_600, "TTL minutes")?;
        let args = vec![
            "relay".to_owned(),
            "token".to_owned(),
            "--ttl-minutes".to_owned(),
            ttl.to_string(),
            "--".to_owned(),
            id,
        ];
        let val = self.run_warp_admin_json(&args).await?;
        let token = val
            .get("token")
            .or_else(|| val.get("registration_token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        Ok(MintedWarpToken {
            kind: "relay_token".to_owned(),
            label: "Relay registration token".to_owned(),
            command: build_relay_run_command(
                &self.control_url,
                &token,
                "https://relay.example",
                "eu-central",
            ),
            token,
            control_url: Some(self.control_url.clone()),
            relay_url: None,
            edge_url: None,
            expires_at: val
                .get("expires_at")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            details: BTreeMap::new(),
        })
    }

    pub async fn delete_relay(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "relay ID")?;
        self.run_warp_admin_cmd(&[
            "relay".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted relay"))
    }

    // --- Security: Policies, Posture, Tags, Node Groups ---

    pub async fn add_policy_rule(&self, req: &AddPolicyRuleReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_safe_text(&req.name, "policy name", false)?;
        let action = if req.action.eq_ignore_ascii_case("deny") {
            "deny"
        } else {
            "allow"
        };
        let src = assert_selector(&req.src, "source selector")?;
        let dst = assert_selector(&req.dst, "destination selector")?;
        let proto = assert_token(&req.protocol.to_ascii_lowercase(), "protocol")?;
        let ports = assert_ports(&req.ports)?;
        let priority = assert_range(req.priority, 0, 100_000, "priority")?;
        let mut args = vec![
            "policy".to_owned(),
            "add".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--action".to_owned(),
            action.to_owned(),
            "--src".to_owned(),
            src,
            "--dst".to_owned(),
            dst,
            "--protocol".to_owned(),
            proto,
            "--ports".to_owned(),
            ports,
            "--priority".to_owned(),
            priority.to_string(),
        ];
        if let Some(net) = req.network_id.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--network".to_owned());
            args.push(assert_id(net, "network ID")?);
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added policy rule {name}")))
    }

    pub async fn delete_policy_rule(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "policy ID")?;
        self.run_warp_admin_cmd(&[
            "policy".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted policy rule"))
    }

    pub async fn add_posture_definition(&self, req: &AddPostureDefReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_safe_text(&req.name, "posture name", false)?;
        let expr = assert_safe_text(&req.expression, "posture expression", false)?;
        let enf = match req.enforcement.trim() {
            "monitor" => "monitor",
            "enforce" => "enforce",
            _ => "warn",
        };
        let rem = assert_safe_text(&req.remediation, "remediation", true)?;
        let mut args = vec![
            "posture".to_owned(),
            "add".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--expression".to_owned(),
            expr,
            "--enforcement".to_owned(),
            enf.to_owned(),
            "--remediation".to_owned(),
            rem,
        ];
        if let Some(net) = req.network_id.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--network".to_owned());
            args.push(assert_id(net, "network ID")?);
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added posture check {name}")))
    }

    pub async fn delete_posture_definition(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "posture ID")?;
        self.run_warp_admin_cmd(&[
            "posture".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted posture check"))
    }

    pub async fn set_posture_enforcement(&self, mode: &str) -> BffResult<ActionResult> {
        let enf = match mode.trim() {
            "monitor" => "monitor",
            "enforce" => "enforce",
            _ => "warn",
        };
        self.run_warp_admin_cmd(&[
            "posture".to_owned(),
            "enforcement".to_owned(),
            "--mode".to_owned(),
            enf.to_owned(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Posture enforcement set to {enf}")))
    }

    pub async fn recheck_posture(&self, req: &PostureRecheckReq) -> BffResult<ActionResult> {
        self.signed_admin_post(
            "/internal/v1/posture/recheck",
            &serde_json::json!({ "endpoint_id": req.endpoint_id }),
        )
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!(
            "posture recheck sent to {}",
            req.endpoint_id
        )))
    }

    pub async fn add_tag_definition(&self, req: &AddTagDefReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_tag(&req.name, "tag name")?;
        let desc = assert_safe_text(&req.description, "description", true)?;
        let mut args = vec![
            "tag".to_owned(),
            "add".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--description".to_owned(),
            desc,
        ];
        if req.auto_approve {
            args.push("--auto-approve".to_owned());
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Created tag tag:{name}")))
    }

    pub async fn delete_tag_definition(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "tag ID")?;
        self.run_warp_admin_cmd(&[
            "tag".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted tag definition"))
    }

    pub async fn add_node_group(&self, req: &AddNodeGroupReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_net_name(&req.name, "group name")?;
        let desc = assert_safe_text(&req.description, "description", true)?;
        let snap = self.snapshot().await.unwrap_or_default();
        let mut args = vec![
            "group".to_owned(),
            "add".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--description".to_owned(),
            desc,
        ];
        for raw_member in &req.endpoint_ids {
            let trimmed = raw_member.trim();
            if trimmed.is_empty() {
                continue;
            }
            let resolved = snap
                .devices
                .iter()
                .find(|d| d.endpoint_id == trimmed || d.name.eq_ignore_ascii_case(trimmed))
                .map(|d| d.endpoint_id.as_str())
                .unwrap_or(trimmed);
            args.push("--endpoint".to_owned());
            args.push(assert_id(resolved, "endpoint ID")?);
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Created node group group:{name}")))
    }

    pub async fn delete_node_group(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "group ID")?;
        self.run_warp_admin_cmd(&[
            "group".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted node group"))
    }

    // --- Admin: Users, Roles, API Keys, Ops ---

    pub async fn invite_user(&self, req: &InviteUserReq) -> BffResult<ActionResult> {
        let name = assert_safe_text(&req.name, "user name", false)?;
        let email = assert_token(&req.email, "email")?;
        let role = assert_token(&req.role, "role")?;
        let args = vec![
            "user".to_owned(),
            "invite".to_owned(),
            "--name".to_owned(),
            name,
            "--email".to_owned(),
            email.clone(),
            "--role".to_owned(),
            role.clone(),
        ];
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Invited {email} as {role}")))
    }

    pub async fn set_user_role(&self, user_id: &str, role: &str) -> BffResult<ActionResult> {
        let uid = assert_id(user_id, "user ID")?;
        let clean_role = assert_token(role, "role")?;
        self.run_warp_admin_cmd(&[
            "user".to_owned(),
            "set-role".to_owned(),
            "--role".to_owned(),
            clean_role.clone(),
            "--".to_owned(),
            uid,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Updated user role to {clean_role}")))
    }

    pub async fn delete_user(&self, user_id: &str) -> BffResult<ActionResult> {
        let uid = assert_id(user_id, "user ID")?;
        self.run_warp_admin_cmd(&["user".to_owned(), "delete".to_owned(), "--".to_owned(), uid])
            .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Removed user"))
    }

    pub async fn add_role(&self, req: &AddRoleReq) -> BffResult<ActionResult> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_token(&req.name, "role name")?;
        let pos = assert_range(req.position, 0, 100_000, "position")?;
        let mut args = vec![
            "role".to_owned(),
            "add".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--position".to_owned(),
            pos.to_string(),
        ];
        for perm in &req.permissions {
            args.push("--permission".to_owned());
            args.push(assert_token(perm, "permission")?);
        }
        self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Created role {name}")))
    }

    pub async fn delete_role(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "role ID")?;
        self.run_warp_admin_cmd(&[
            "role".to_owned(),
            "delete".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Deleted role"))
    }

    pub async fn create_api_key(&self, req: &CreateApiKeyReq) -> BffResult<MintedWarpToken> {
        let org = assert_id(&req.org, "organization")?;
        let name = assert_safe_text(&req.name, "API key name", false)?;
        let ttl_days = assert_range(req.ttl_days, 1, 3650, "TTL days")?;
        let mut args = vec![
            "api-key".to_owned(),
            "create".to_owned(),
            "--org".to_owned(),
            org,
            "--name".to_owned(),
            name.clone(),
            "--ttl-days".to_owned(),
            ttl_days.to_string(),
        ];
        for scope in &req.scopes {
            args.push("--scope".to_owned());
            args.push(assert_token(scope, "scope")?);
        }
        let val = self.run_warp_admin_json(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        let secret = val
            .get("secret")
            .or_else(|| val.get("token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let expires_at = val
            .get("expires_at")
            .or_else(|| val.get("api_key").and_then(|k| k.get("expires_at")))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        Ok(MintedWarpToken {
            kind: "api_key".to_owned(),
            label: format!("API key {name}"),
            command: format!("export WARP_API_KEY=\"{secret}\""),
            token: secret,
            control_url: Some(self.control_url.clone()),
            relay_url: None,
            edge_url: None,
            expires_at,
            details: BTreeMap::new(),
        })
    }

    pub async fn revoke_api_key(&self, id: &str) -> BffResult<ActionResult> {
        let clean = assert_id(id, "API key ID")?;
        self.run_warp_admin_cmd(&[
            "api-key".to_owned(),
            "revoke".to_owned(),
            "--".to_owned(),
            clean,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Revoked API key"))
    }

    pub async fn run_migrations(&self) -> BffResult<MigrationResult> {
        let val = self
            .run_warp_admin_json(&["db".to_owned(), "migrate".to_owned()])
            .await?;
        self.cache.invalidate("warp:snapshot").await;
        serde_json::from_value(val)
            .map_err(|e| BffError::upstream(format!("invalid migration result: {e}")))
    }

    pub async fn generate_keys(&self) -> BffResult<MintedWarpToken> {
        let out = Command::new(&self.warp_bin)
            .args(["admin", "--json", "gen-key"])
            .output()
            .await
            .map_err(|e| BffError::upstream(format!("failed to invoke warp admin gen-key: {e}")))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if !out.status.success() {
            return Err(BffError::upstream(format!(
                "warp admin gen-key failed: {}",
                if stderr.trim().is_empty() {
                    stdout.trim()
                } else {
                    stderr.trim()
                }
            )));
        }
        let val: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|e| BffError::upstream(format!("invalid gen-key JSON: {e}")))?;
        let policy_key = val
            .get("policy_key_base64")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let pubkey = val
            .get("policy_pubkey_hex")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let service_secret = val
            .get("service_secret_hex")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let audit_hmac = val
            .get("audit_hmac_key_hex")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let mut details = BTreeMap::new();
        details.insert("WARP_POLICY_KEY".to_owned(), policy_key.clone());
        details.insert("WARP_POLICY_PUBKEY".to_owned(), pubkey);
        details.insert("WARP_SERVICE_SECRET".to_owned(), service_secret.clone());
        details.insert("WARP_AUDIT_HMAC_KEY".to_owned(), audit_hmac.clone());
        Ok(MintedWarpToken {
            kind: "gen_key".to_owned(),
            label: "Generated deployment secrets".to_owned(),
            token: policy_key.clone(),
            command: format!(
                "WARP_POLICY_KEY=\"{policy_key}\"\nWARP_SERVICE_SECRET=\"{service_secret}\"\nWARP_AUDIT_HMAC_KEY=\"{audit_hmac}\""
            ),
            control_url: None,
            relay_url: None,
            edge_url: None,
            expires_at: None,
            details,
        })
    }

    /// Verifies audit hash-chain integrity via `warp admin --json audit verify --org <org>`.
    pub async fn verify_audit(&self, org_opt: Option<&str>) -> BffResult<AuditVerifyResult> {
        let org = match org_opt.map(str::trim).filter(|s| !s.is_empty()) {
            Some(o) => assert_id(o, "organization")?,
            None => {
                let snap = self.snapshot().await.unwrap_or_default();
                let fallback = snap
                    .organizations
                    .first()
                    .map(|o| o.slug.as_str())
                    .unwrap_or("default");
                assert_id(fallback, "organization")?
            }
        };
        let args = vec![
            "audit".to_owned(),
            "verify".to_owned(),
            "--org".to_owned(),
            org.clone(),
        ];
        let (ok_status, stdout, stderr) = self.run_warp_admin_raw(&args).await?;
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&stdout) {
            let ok = val
                .get("ok")
                .or_else(|| val.get("valid"))
                .and_then(|v| v.as_bool())
                .unwrap_or(ok_status);
            let verified = val
                .get("events_verified")
                .or_else(|| val.get("events_checked"))
                .or_else(|| val.get("events"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let err_str = val.get("error").and_then(|v| v.as_str()).map(str::to_owned);
            let org_out = val
                .get("org")
                .and_then(|v| v.as_str())
                .unwrap_or(&org)
                .to_owned();
            let message = val
                .get("message")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if ok {
                        format!("Audit chain verified for {org_out} ({verified} events)")
                    } else {
                        format!(
                            "Audit chain failed: {}",
                            err_str.as_deref().unwrap_or("broken")
                        )
                    }
                });
            return Ok(AuditVerifyResult {
                org: org_out,
                ok,
                events_verified: verified,
                events_checked: verified,
                first_sequence: val.get("first_sequence").and_then(|v| v.as_u64()),
                last_sequence: val.get("last_sequence").and_then(|v| v.as_u64()),
                broken_at: val.get("broken_at").and_then(|v| v.as_u64()),
                error: err_str,
                message,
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
            org,
            ok: ok_status,
            events_verified: 0,
            events_checked: 0,
            first_sequence: None,
            last_sequence: None,
            broken_at: None,
            error: if ok_status { None } else { Some(msg.clone()) },
            message: msg,
        })
    }

    // --- Direct P2P Mesh ---

    pub async fn create_p2p_mesh(&self, req: &CreateP2pMeshReq) -> BffResult<ActionResult> {
        let name = assert_net_name(&req.name, "P2P mesh name")?;
        let cidr = assert_cidr(&req.cidr)?;
        let mut args = vec![
            "create".to_owned(),
            "--name".to_owned(),
            name.clone(),
            "--cidr".to_owned(),
            cidr,
        ];
        if req.open {
            args.push("--open".to_owned());
        }
        if let Some(h) = req.hostname.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--hostname".to_owned());
            args.push(assert_host(h, "hostname")?);
        }
        self.run_warp_client_cmd(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Created Direct P2P mesh {name}")))
    }

    pub async fn join_p2p_mesh(&self, req: &JoinP2pMeshReq) -> BffResult<ActionResult> {
        let code = assert_id(&req.invite_code, "invite code")?;
        let mut args = vec!["join".to_owned()];
        if let Some(h) = req.hostname.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--hostname".to_owned());
            args.push(assert_host(h, "hostname")?);
        }
        args.push("--".to_owned());
        args.push(code);
        self.run_warp_client_cmd(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok("Joined Direct P2P mesh"))
    }

    pub async fn mint_p2p_invite(
        &self,
        network: &str,
        req: &MintP2pInviteReq,
    ) -> BffResult<MintedWarpToken> {
        let net = assert_id(network, "network")?;
        let exp = assert_duration(&req.expires)?;
        let mut args = vec!["invite".to_owned(), "--expires".to_owned(), exp];
        if req.reusable {
            args.push("--reusable".to_owned());
        }
        if req.require_approval {
            args.push("--require-approval".to_owned());
        }
        args.push("--".to_owned());
        args.push(net.clone());
        let stdout = self.run_warp_client_cmd(&args).await?;
        let code = stdout
            .split_whitespace()
            .next_back()
            .unwrap_or(stdout.trim())
            .to_owned();
        Ok(MintedWarpToken {
            kind: "p2p_invite".to_owned(),
            label: format!("P2P invite for {net}"),
            command: build_p2p_join_command(&code),
            token: code,
            control_url: None,
            relay_url: None,
            edge_url: None,
            expires_at: None,
            details: BTreeMap::new(),
        })
    }

    pub async fn accept_p2p_request(
        &self,
        network: &str,
        peer_id: &str,
    ) -> BffResult<ActionResult> {
        let net = assert_id(network, "network")?;
        let peer = assert_id(peer_id, "peer ID")?;
        self.run_warp_client_cmd(&[
            "accept".to_owned(),
            "--network".to_owned(),
            net.clone(),
            "--".to_owned(),
            peer,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Accepted P2P peer on {net}")))
    }

    pub async fn deny_p2p_request(&self, network: &str, peer_id: &str) -> BffResult<ActionResult> {
        let net = assert_id(network, "network")?;
        let peer = assert_id(peer_id, "peer ID")?;
        self.run_warp_client_cmd(&[
            "deny".to_owned(),
            "--network".to_owned(),
            net.clone(),
            "--".to_owned(),
            peer,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Denied P2P peer on {net}")))
    }

    pub async fn kick_p2p_peer(&self, network: &str, peer_id: &str) -> BffResult<ActionResult> {
        let net = assert_id(network, "network")?;
        let peer = assert_id(peer_id, "peer ID")?;
        self.run_warp_client_cmd(&[
            "kick".to_owned(),
            "--network".to_owned(),
            net.clone(),
            "--".to_owned(),
            peer,
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Kicked P2P peer on {net}")))
    }

    pub async fn add_p2p_firewall_rule(
        &self,
        network: &str,
        req: &AddP2pFirewallRuleReq,
    ) -> BffResult<ActionResult> {
        let net = assert_id(network, "network")?;
        let dir = if req.direction.eq_ignore_ascii_case("outbound") {
            "outbound"
        } else {
            "inbound"
        };
        let act = if req.action.eq_ignore_ascii_case("deny") {
            "deny"
        } else {
            "allow"
        };
        let proto = match req.protocol.to_ascii_lowercase().as_str() {
            "udp" => "udp",
            "icmp" => "icmp",
            "any" => "any",
            _ => "tcp",
        };
        let mut args = vec![
            "firewall".to_owned(),
            "add".to_owned(),
            "--network".to_owned(),
            net.clone(),
            dir.to_owned(),
            act.to_owned(),
            "--protocol".to_owned(),
            proto.to_owned(),
        ];
        let ports = req.ports.trim();
        if !ports.is_empty() && ports != "*" {
            args.push("--port".to_owned());
            args.push(assert_ports(ports)?);
        }
        let peer = req.peer.trim();
        if !peer.is_empty() && peer != "*" {
            args.push("--peer".to_owned());
            args.push(assert_selector(peer, "peer")?);
        }
        self.run_warp_client_cmd(&args).await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Added P2P firewall rule on {net}")))
    }

    pub async fn remove_p2p_firewall_rule(
        &self,
        network: &str,
        index: u32,
    ) -> BffResult<ActionResult> {
        let idx = assert_range(index, 0, 100_000, "rule index")?;
        self.run_warp_client_cmd(&[
            "firewall".to_owned(),
            "remove".to_owned(),
            "--".to_owned(),
            idx.to_string(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Removed P2P firewall rule on {network}")))
    }

    pub async fn upgrade_p2p_to_managed(
        &self,
        _network: &str,
        target_network_id: &str,
    ) -> BffResult<MintedWarpToken> {
        let target = assert_id(target_network_id, "target network ID")?;
        let minted = self
            .mint_enroll_token(&MintEnrollTokenReq {
                organization_id: String::new(),
                network_id: target,
                tags: vec!["migrated-p2p".to_owned()],
                ttl_seconds: 3600,
            })
            .await?;
        self.run_warp_client_cmd(&[
            "upgrade-to-managed".to_owned(),
            "--control-url".to_owned(),
            self.control_url.clone(),
            "--token".to_owned(),
            minted.token.clone(),
        ])
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(MintedWarpToken {
            kind: "enrollment_token".to_owned(),
            label: "Upgraded P2P mesh to managed control plane".to_owned(),
            command: build_upgrade_command(&self.control_url, &minted.token),
            token: minted.token,
            control_url: Some(self.control_url.clone()),
            relay_url: None,
            edge_url: None,
            expires_at: minted.expires_at,
            details: BTreeMap::new(),
        })
    }

    pub async fn leave_p2p_mesh(&self, network: &str) -> BffResult<ActionResult> {
        let net = assert_id(network, "network")?;
        self.run_warp_client_cmd(&["leave".to_owned(), "--network".to_owned(), net.clone()])
            .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(action_ok(format!("Left P2P mesh {net}")))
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

fn is_uuid_like(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter().all(|c| c.is_ascii_hexdigit() || *c == b'-')
}

fn parse_direct_requests(stdout: &str) -> Vec<DirectJoinRequest> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((idx_part, rest)) = trimmed.split_once(':') else {
            continue;
        };
        if !idx_part.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let mut parts = rest.trim().splitn(2, char::is_whitespace);
        let Some(peer_id) = parts.next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let hostname = parts.next().unwrap_or("").trim();
        if hostname.is_empty() {
            continue;
        }
        out.push(DirectJoinRequest {
            peer_id: peer_id.to_owned(),
            hostname: hostname.to_owned(),
            requested_at: String::new(),
            invite_id: String::new(),
        });
    }
    out
}

fn unwrap_rust_opt(raw: &str) -> String {
    let s = raw.trim();
    if s == "None" {
        return "*".to_owned();
    }
    if let Some(inner) = s.strip_prefix("Some(").and_then(|v| v.strip_suffix(')')) {
        let clean = inner.trim_matches('"');
        return if clean.is_empty() {
            "*".to_owned()
        } else {
            clean.to_owned()
        };
    }
    s.to_owned()
}

fn parse_direct_firewall(stdout: &str) -> Vec<DirectFirewallRule> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((idx_str, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let Ok(index) = idx_str.trim().parse::<u32>() else {
            continue;
        };
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.len() < 5 {
            continue;
        }
        let direction = tokens[0].to_ascii_lowercase();
        let action = tokens[1].to_ascii_lowercase();
        let protocol = tokens[2].to_ascii_lowercase();
        let ports = tokens[3]
            .strip_prefix("ports=")
            .map(unwrap_rust_opt)
            .unwrap_or_else(|| "*".to_owned());
        let peer = tokens[4]
            .strip_prefix("peer=")
            .map(unwrap_rust_opt)
            .unwrap_or_else(|| "*".to_owned());
        out.push(DirectFirewallRule {
            index,
            direction,
            action,
            protocol,
            ports,
            peer,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn sqlite_snapshot_reads_full_and_minimal_schemas() {
        let dir = std::env::temp_dir().join(format!("halo-warp-sqlite-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let db_path = dir.join("full.db");
        let _ = std::fs::remove_file(&db_path);

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE organizations (id TEXT, name TEXT, slug TEXT, quick_enroll_enabled INT, snapshot_version INT, created_at TEXT);
             INSERT INTO organizations VALUES ('o1', 'Bresilla', 'bresilla', 1, 5, '2026-12-01T00:00:00Z');
             CREATE TABLE networks (id TEXT, organization_id TEXT, name TEXT, cidr TEXT, mtu INT, default_action TEXT, icmp_policy TEXT, version INT, created_at TEXT);
             INSERT INTO networks VALUES ('n1', 'o1', 'core', '10.70.0.0/24', 1280, 'allow', 'allow', 2, '2026-12-01T00:00:00Z');
             CREATE TABLE devices (endpoint_id TEXT, organization_id TEXT, name TEXT, device_type TEXT, tenant_ipv6 TEXT, public_ip TEXT, agent_connected INT, last_seen TEXT, network_id TEXT, assigned_ip TEXT, membership_status TEXT, tags TEXT, labels TEXT, os TEXT, latency_ms REAL, path TEXT, exit_node INT, send_consent TEXT);
             INSERT INTO devices VALUES ('ep1', 'o1', 'hive', 'agent', 'fd7a::1', '1.2.3.4', 1, '2026-12-13T00:00:00Z', 'n1', '10.70.0.2', 'active', '[\"server\",\"builder\"]', '{\"env\":\"prod\"}', 'linux', 4.2, 'direct', 1, 'auto_accept');
             CREATE TABLE domains (id TEXT, organization_id TEXT, domain TEXT, edge_id TEXT, tls_mode TEXT, verified INT, cert_valid_until TEXT, created_at TEXT);
             INSERT INTO domains VALUES ('d1', 'o1', 'bresilla.app', NULL, 'wildcard_cert', 1, '2027-01-01', '2026-12-01');
             CREATE TABLE subnet_routes (id TEXT, network_id TEXT, endpoint_id TEXT, cidr TEXT, description TEXT, enabled INT);
             INSERT INTO subnet_routes VALUES ('sr1', 'n1', 'ep1', '192.168.10.0/24', 'LAN', 1);
             CREATE TABLE hostname_routes (id TEXT, network_id TEXT, endpoint_id TEXT, hostname TEXT, target_ip TEXT, enabled INT);
             INSERT INTO hostname_routes VALUES ('hr1', 'n1', 'ep1', 'db.warp', '10.70.0.2', 1);
             CREATE TABLE tunnel_routing_rules (id TEXT, tunnel_id TEXT, kind TEXT, match_pattern TEXT, target_port INT, strip_prefix INT, priority INT, enabled INT);
             INSERT INTO tunnel_routing_rules VALUES ('tr1', 't1', 'path', '/api/*', 8081, 1, 100, 1);
             CREATE TABLE ssh_policies (id TEXT, organization_id TEXT, network_id TEXT, name TEXT, src TEXT, dst TEXT, allowed_users TEXT, record_session INT, action TEXT, priority INT);
             INSERT INTO ssh_policies VALUES ('sp1', 'o1', NULL, 'admins', 'tag:admin', 'tag:server', '[\"root\"]', 1, 'allow', 100);
             CREATE TABLE internal_cas (id TEXT, organization_id TEXT, common_name TEXT, fingerprint TEXT, status TEXT, not_after TEXT, issued_certs INT, created_at TEXT);
             INSERT INTO internal_cas VALUES ('ca1', 'o1', 'Mesh CA', 'sha256:abc', 'active', '2030-01-01', 4, '2026-12-01');
             CREATE TABLE tag_definitions (id TEXT, organization_id TEXT, name TEXT, description TEXT, auto_approve INT, created_at TEXT);
             INSERT INTO tag_definitions VALUES ('tg1', 'o1', 'server', 'infra', 0, '2026-12-01');
             CREATE TABLE node_groups (id TEXT, organization_id TEXT, name TEXT, description TEXT, endpoint_ids TEXT);
             INSERT INTO node_groups VALUES ('ng1', 'o1', 'infra', 'core', '[\"ep1\"]');
             CREATE TABLE posture_definitions (id TEXT, organization_id TEXT, network_id TEXT, name TEXT, expression TEXT, enforcement TEXT, remediation TEXT, enabled INT);
             INSERT INTO posture_definitions VALUES ('pd1', 'o1', NULL, 'disk-enc', 'disk == true', 'enforce', 'LUKS', 1);
             CREATE TABLE posture_evaluations (endpoint_id TEXT, score INT, compliant INT, passed TEXT, failed TEXT, evaluated_at TEXT);
             INSERT INTO posture_evaluations VALUES ('ep1', 100, 1, '[\"disk-enc\"]', '[]', '2026-12-13');
             CREATE TABLE users (id TEXT, name TEXT, email TEXT, role TEXT, status TEXT, last_active_at TEXT, created_at TEXT);
             INSERT INTO users VALUES ('u1', 'Trim', 'trim@bresilla.com', 'owner', 'active', '2026-12-13', '2026-12-01');
             CREATE TABLE roles (id TEXT, organization_id TEXT, name TEXT, position INT, permissions TEXT);
             INSERT INTO roles VALUES ('r1', 'o1', 'owner', 1000, '[\"*\"]');
             CREATE TABLE api_keys (id TEXT, organization_id TEXT, name TEXT, prefix TEXT, scopes TEXT, expires_at TEXT, revoked_at TEXT, created_at TEXT);
             INSERT INTO api_keys VALUES ('k1', 'o1', 'ci', 'wk_12345', '[\"network:read\"]', '2027-01-01', NULL, '2026-12-01');
             CREATE TABLE auth_tokens (id TEXT, subject TEXT, name TEXT, alg TEXT, scopes TEXT, created_at TEXT, expires_at TEXT, revoked INT);
             INSERT INTO auth_tokens VALUES ('at1', 'sub', 'tok', 'ml-dsa', '[\"all\"]', '2026-12-01', NULL, 0);",
        )
        .unwrap();
        drop(conn);

        let snap = read_warp_sqlite_snapshot(&db_path).unwrap();
        assert_eq!(snap.devices.len(), 1);
        let d = &snap.devices[0];
        assert_eq!(d.network_id.as_deref(), Some("n1"));
        assert_eq!(d.assigned_ip.as_deref(), Some("10.70.0.2"));
        assert_eq!(d.membership_status.as_deref(), Some("active"));
        assert_eq!(d.tags, vec!["server", "builder"]);
        assert_eq!(d.labels.get("env").map(String::as_str), Some("prod"));
        assert_eq!(d.os.as_deref(), Some("linux"));
        assert_eq!(d.latency_ms, Some(4.2));
        assert_eq!(d.path.as_deref(), Some("direct"));
        assert!(d.exit_node);
        assert_eq!(d.send_consent.as_deref(), Some("auto_accept"));

        assert_eq!(snap.domains.len(), 1);
        assert_eq!(snap.subnet_routes.len(), 1);
        assert_eq!(snap.hostname_routes.len(), 1);
        assert_eq!(snap.tunnel_rules.len(), 1);
        assert_eq!(snap.ssh_policies.len(), 1);
        assert_eq!(snap.internal_cas.len(), 1);
        assert_eq!(snap.tags.len(), 1);
        assert_eq!(snap.node_groups.len(), 1);
        assert_eq!(snap.posture_definitions.len(), 1);
        assert_eq!(snap.posture_evaluations.len(), 1);
        assert_eq!(snap.users.len(), 1);
        assert_eq!(snap.roles.len(), 1);
        assert_eq!(snap.api_keys.len(), 1);
        assert_eq!(snap.auth_tokens.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cli_commands_match_warp_admin_contract() {
        let dir = std::env::temp_dir().join(format!("halo-warp-cli-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let log_file = dir.join("argv.log");
        let fake_bin = dir.join("warp");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> \"{}\"\ncase \"$*\" in\n  *\"token create\"*) echo '{{\"token\":\"wt_test123\",\"expires_at\":\"2027-01-01T00:00:00Z\"}}' ;;\n  *\"audit verify\"*) echo '{{\"org\":\"bresilla\",\"ok\":true,\"events_verified\":42,\"first_sequence\":1,\"last_sequence\":42}}' ;;\n  *) echo '{{\"ok\":true}}' ;;\nesac\n",
            log_file.display()
        );
        std::fs::write(&fake_bin, script).unwrap();
        std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let cfg = WarpPluginConfig {
            warp_bin: fake_bin.to_string_lossy().into_owned(),
            database_url: Some("sqlite:///tmp/test.db".to_owned()),
            control_url: "https://warp.bresilla.com".to_owned(),
            edge_domain: "bresilla.app".to_owned(),
            ..Default::default()
        };
        let plugin = WarpPlugin::new(cfg);

        let minted = plugin
            .backend()
            .mint_enroll_token(&MintEnrollTokenReq {
                organization_id: "o1".into(),
                network_id: "net-1".into(),
                tags: vec!["server".into()],
                ttl_seconds: 3600,
            })
            .await
            .unwrap();
        assert_eq!(minted.token, "wt_test123");
        assert!(minted.command.contains(
            "sudo warp enroll --control-url https://warp.bresilla.com --token wt_test123"
        ));

        let verified = plugin
            .backend()
            .verify_audit(Some("bresilla"))
            .await
            .unwrap();
        assert!(verified.ok);
        assert_eq!(verified.events_verified, 42);
        assert_eq!(verified.org, "bresilla");

        // Reject argument injection
        assert!(
            plugin
                .backend()
                .delete_org("--database-url=evil")
                .await
                .is_err()
        );

        let log = std::fs::read_to_string(&log_file).unwrap();
        assert!(log.contains("token create --network net-1 --ttl-minutes 60 --tag server"));
        assert!(!log.contains("enroll-token"));
        assert!(log.contains("audit verify --org bresilla"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

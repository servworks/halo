//! Pooled Warp control client, HMAC-signed `/internal/v1/*` admin commands, and cached read-only SQLite snapshots.

use crate::auth::unix_now;
use crate::cache::{BffCache, TokenFileLoader};
use crate::clients::{
    fetch_readyz, proxy_add_ssh_key, proxy_delete_ssh_key, proxy_list_ssh_keys,
    send_json_with_token,
};
use crate::error::{BffError, BffResult};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, SshKeyItem,
    routes::encode_segment,
    warp::{
        AuditLogEntry, AuditVerifyResult, FileTransfer, KillSshReq, MintEnrollTokenReq,
        MintServiceTokenReq, MintedWarpToken, PostureRecheckReq, SshRecording, SshSession,
        StopServeReq, StopTunnelReq, TransferActionReq, WarpDevice, WarpEdge, WarpEnrollmentToken,
        WarpNetwork, WarpOpsStatus, WarpOrg, WarpPolicyRule, WarpRelay, WarpServe, WarpSnapshot,
        WarpStats, WarpTunnel,
    },
};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::Method;
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

type HmacSha256 = Hmac<Sha256>;

pub struct WarpBackend {
    http: reqwest::Client,
    control_url: String,
    admin_url: String,
    service_secret: TokenFileLoader,
    token: TokenFileLoader,
    sqlite_path: Option<PathBuf>,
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
            edge_domain,
            recordings_dir,
            cache,
        }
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
        } else {
            let url = format!("{}/api/v1/admin/snapshot", self.control_url);
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &[])
                .await
                .unwrap_or_default()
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

    /// Mints an enrollment token (`enroll-token`, distinct from PQ auth `token`).
    pub async fn mint_enroll_token(&self, req: &MintEnrollTokenReq) -> BffResult<MintedWarpToken> {
        let url = format!("{}/api/v1/enroll-tokens", self.control_url);
        let body = serde_json::json!({
            "organization_id": req.organization_id,
            "network_id": req.network_id,
            "tags": req.tags,
            "ttl_seconds": req.ttl_seconds,
        });
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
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

    /// Mints a relay, edge, or PQ auth token returning the real control/relay/edge URLs.
    pub async fn mint_service_token(
        &self,
        req: &MintServiceTokenReq,
    ) -> BffResult<MintedWarpToken> {
        let (endpoint, real_relay, real_edge) = match req.kind.as_str() {
            "relay" => (
                format!("{}/api/v1/relays/tokens", self.control_url),
                req.url.clone().or_else(|| Some(self.control_url.clone())),
                None,
            ),
            "edge" => (
                format!("{}/api/v1/edges/tokens", self.control_url),
                None,
                req.url
                    .clone()
                    .or_else(|| Some(format!("https://{}", self.edge_domain))),
            ),
            _ => (format!("{}/api/v1/tokens", self.control_url), None, None),
        };
        let body = serde_json::json!({
            "name": req.name,
            "region": req.region,
            "url": req.url,
            "ttl_seconds": req.ttl_seconds,
        });
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &endpoint,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("warp:snapshot").await;
        Ok(MintedWarpToken {
            kind: req.kind.clone(),
            token: val
                .get("token")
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

    /// Verifies audit hash-chain integrity, parsing JSON reports cleanly even on non-2xx/exit-1.
    pub async fn verify_audit(&self) -> BffResult<AuditVerifyResult> {
        let url = format!("{}/api/v1/audit/verify", self.control_url);
        let mut req = self.http.post(&url);
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let res = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("audit verify failed: {e}")))?;
        let ok_status = res.status().is_success();
        let text = res.text().await.unwrap_or_default();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
            return Ok(AuditVerifyResult {
                ok: val.get("ok").and_then(|v| v.as_bool()).unwrap_or(ok_status),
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
        Ok(AuditVerifyResult {
            ok: ok_status,
            events_checked: 0,
            broken_at: None,
            message: if text.trim().is_empty() {
                "audit verification finished".to_owned()
            } else {
                text.trim().chars().take(240).collect()
            },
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
            "{}/api/v1/ssh/sessions/{}/recording",
            self.control_url,
            encode_segment(session_id)
        );
        let content = crate::clients::send_text_with_token(
            &self.http,
            &self.token,
            Method::GET,
            &url,
            None,
            &[],
        )
        .await?;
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

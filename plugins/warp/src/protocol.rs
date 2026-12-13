//! DTOs and actions for the `warp` (mesh, tunnels, serves, SSH, posture & audit) app.

use halo_protocol::ReadyzInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpStats {
    pub organizations: u64,
    pub networks: u64,
    pub devices_total: u64,
    pub devices_online: u64,
    pub edges_total: u64,
    pub edges_healthy: u64,
    pub relays_total: u64,
    pub relays_healthy: u64,
    pub tunnels_total: u64,
    pub tunnels_active: u64,
    pub enrollment_tokens_active: u64,
    pub policies: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpOrg {
    pub id: String,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub quick_enroll_enabled: bool,
    #[serde(default)]
    pub snapshot_version: i64,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpNetwork {
    pub id: String,
    pub organization_id: String,
    pub name: String,
    pub cidr: String,
    #[serde(default = "default_mtu")]
    pub mtu: u32,
    #[serde(default)]
    pub default_action: String,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub created_at: String,
}

const fn default_mtu() -> u32 {
    1280
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpEdge {
    pub id: String,
    pub organization_id: String,
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub public_ip: Option<String>,
    #[serde(default)]
    pub capacity_limit: u32,
    #[serde(default)]
    pub active_tunnels: u32,
    pub status: String,
    #[serde(default)]
    pub last_heartbeat_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpRelay {
    pub id: String,
    #[serde(default)]
    pub organization_id: Option<String>,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub region: String,
    pub status: String,
    #[serde(default)]
    pub qad_enabled: bool,
    #[serde(default)]
    pub access_mode: String,
    #[serde(default)]
    pub last_heartbeat_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WarpDevice {
    pub endpoint_id: String,
    pub organization_id: String,
    pub name: String,
    #[serde(default)]
    pub device_type: String,
    #[serde(default)]
    pub tenant_ipv6: String,
    #[serde(default)]
    pub public_ip: Option<String>,
    #[serde(default)]
    pub agent_connected: bool,
    #[serde(default)]
    pub last_seen: String,
    #[serde(default)]
    pub network_id: Option<String>,
    #[serde(default)]
    pub assigned_ip: Option<String>,
    #[serde(default)]
    pub membership_status: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub latency_ms: Option<f64>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub exit_node: bool,
    #[serde(default)]
    pub send_consent: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpTunnel {
    pub id: String,
    pub organization_id: String,
    pub network_id: String,
    pub endpoint_id: String,
    #[serde(default)]
    pub edge_id: Option<String>,
    pub local_port: u16,
    pub protocol: String,
    pub subdomain: String,
    pub public_hostname: String,
    pub status: String,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpServe {
    pub id: String,
    pub organization_id: String,
    pub network_id: String,
    pub endpoint_id: String,
    pub local_port: u16,
    pub protocol: String,
    pub internal_hostname: String,
    pub access_mode: String,
    #[serde(default)]
    pub allowed_tags: Vec<String>,
    pub status: String,
    #[serde(default)]
    pub active_sessions: u32,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpDomain {
    pub id: String,
    pub organization_id: String,
    pub domain: String,
    #[serde(default)]
    pub edge_id: Option<String>,
    pub tls_mode: String,
    pub verified: bool,
    #[serde(default)]
    pub cert_valid_until: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshSession {
    pub id: String,
    pub organization_id: String,
    pub source_endpoint_id: String,
    pub target_endpoint_id: String,
    pub target_user: String,
    pub status: String,
    pub recorded: bool,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransfer {
    pub id: String,
    pub organization_id: String,
    pub sender_endpoint_id: String,
    pub receiver_endpoint_id: String,
    pub filename: String,
    pub size_bytes: u64,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostureDefinition {
    pub id: String,
    pub organization_id: String,
    #[serde(default)]
    pub network_id: Option<String>,
    pub name: String,
    pub expression: String,
    pub enforcement: String,
    #[serde(default)]
    pub remediation: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostureEvaluation {
    pub endpoint_id: String,
    pub score: u32,
    pub compliant: bool,
    #[serde(default)]
    pub passed: Vec<String>,
    #[serde(default)]
    pub failed: Vec<String>,
    pub evaluated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpEnrollmentToken {
    pub token_hash: String,
    pub organization_id: String,
    pub network_id: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub expires_at: String,
    #[serde(default)]
    pub used_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpAuthToken {
    pub id: String,
    pub subject: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub alg: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub created_at: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub revoked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpPolicyRule {
    pub id: String,
    pub organization_id: String,
    #[serde(default)]
    pub network_id: Option<String>,
    pub name: String,
    pub action: String,
    pub src: String,
    pub dst: String,
    pub protocol: String,
    pub ports: String,
    pub priority: i32,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub sequence: u64,
    pub time: String,
    pub actor: String,
    pub action: String,
    pub resource: String,
    pub outcome: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditVerifyResult {
    pub ok: bool,
    pub events_checked: u64,
    #[serde(default)]
    pub broken_at: Option<u64>,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshRecording {
    pub session_id: String,
    pub format: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintedWarpToken {
    pub kind: String,
    pub token: String,
    #[serde(default)]
    pub control_url: Option<String>,
    #[serde(default)]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub edge_url: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpOpsStatus {
    pub control_url: String,
    pub edge_domain: String,
    pub posture_enforcement: String,
    pub last_audit_ok: bool,
    pub last_audit_events: u64,
    pub readyz: ReadyzInfo,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WarpSnapshot {
    pub stats: WarpStats,
    pub ops: WarpOpsStatus,
    #[serde(default)]
    pub organizations: Vec<WarpOrg>,
    #[serde(default)]
    pub networks: Vec<WarpNetwork>,
    #[serde(default)]
    pub edges: Vec<WarpEdge>,
    #[serde(default)]
    pub relays: Vec<WarpRelay>,
    #[serde(default)]
    pub devices: Vec<WarpDevice>,
    #[serde(default)]
    pub tunnels: Vec<WarpTunnel>,
    #[serde(default)]
    pub serves: Vec<WarpServe>,
    #[serde(default)]
    pub domains: Vec<WarpDomain>,
    #[serde(default)]
    pub ssh_sessions: Vec<SshSession>,
    #[serde(default)]
    pub transfers: Vec<FileTransfer>,
    #[serde(default)]
    pub posture_definitions: Vec<PostureDefinition>,
    #[serde(default)]
    pub posture_evaluations: Vec<PostureEvaluation>,
    #[serde(default)]
    pub enrollment_tokens: Vec<WarpEnrollmentToken>,
    #[serde(default)]
    pub auth_tokens: Vec<WarpAuthToken>,
    #[serde(default)]
    pub policies: Vec<WarpPolicyRule>,
    #[serde(default)]
    pub audit_logs: Vec<AuditLogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KillSshReq {
    pub session_id: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopTunnelReq {
    pub tunnel_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopServeReq {
    pub serve_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferActionReq {
    pub transfer_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostureRecheckReq {
    pub endpoint_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintEnrollTokenReq {
    pub organization_id: String,
    pub network_id: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_ttl_hour")]
    pub ttl_seconds: u64,
}

const fn default_ttl_hour() -> u64 {
    3600
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintServiceTokenReq {
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub ttl_seconds: Option<u64>,
}

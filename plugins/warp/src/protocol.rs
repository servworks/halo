//! DTOs, request payloads, and shared domain helpers for the `warp` plugin.

use halo_protocol::ReadyzInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::IpAddr;

pub const ADMINS_ONLY_MSG: &str = "This service is restricted to warp administrators.";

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
    pub icmp_policy: Option<String>,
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
    pub cert_valid_until: Option<String>,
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
    pub exit_allowed_cidrs: Vec<String>,
    #[serde(default)]
    pub inactivity_ttl: Option<String>,
    #[serde(default)]
    pub expired_at: Option<String>,
    #[serde(default)]
    pub send_consent: Option<String>,
    #[serde(default)]
    pub send_inbox_path: Option<String>,
    #[serde(default)]
    pub send_pin_blobs: bool,
    #[serde(default)]
    pub effective_config: Option<serde_json::Value>,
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
    pub basic_auth_user: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelRoutingRule {
    pub id: String,
    pub tunnel_id: String,
    pub kind: String,
    pub match_pattern: String,
    #[serde(default)]
    pub target_endpoint_id: Option<String>,
    pub target_port: u16,
    #[serde(default)]
    pub strip_prefix: bool,
    #[serde(default)]
    pub priority: i32,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

const fn default_true() -> bool {
    true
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
    pub error_message: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServeSession {
    pub id: String,
    pub serve_id: String,
    pub peer_endpoint_id: String,
    #[serde(default)]
    pub peer_hostname: Option<String>,
    #[serde(default)]
    pub connected_at: String,
    #[serde(default)]
    pub bytes_in: u64,
    #[serde(default)]
    pub bytes_out: u64,
    #[serde(default)]
    pub last_seen_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelRequestLog {
    pub id: String,
    pub tunnel_id: String,
    #[serde(default)]
    pub organization_id: String,
    pub method: String,
    pub path: String,
    pub status_code: u16,
    #[serde(default)]
    pub latency_ms: u64,
    #[serde(default)]
    pub source_ip: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeHeartbeat {
    pub id: String,
    pub edge_id: String,
    #[serde(default)]
    pub active_tunnels: u32,
    #[serde(default)]
    pub recorded_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RelayHeartbeat {
    pub id: String,
    pub relay_id: String,
    #[serde(default)]
    pub recorded_at: String,
    #[serde(default)]
    pub active_connections: u64,
    #[serde(default)]
    pub bytes_forwarded: u64,
    #[serde(default)]
    pub metrics: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgUsageMonthly {
    pub organization_id: String,
    pub month: i64,
    #[serde(default)]
    pub relay_bytes: u64,
    #[serde(default)]
    pub public_tunnel_bytes: u64,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InternalCertificate {
    pub id: String,
    pub organization_id: String,
    pub endpoint_id: String,
    pub hostname: String,
    pub fingerprint_sha256: String,
    #[serde(default)]
    pub not_before: String,
    #[serde(default)]
    pub not_after: String,
    #[serde(default)]
    pub revoked_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRevision {
    pub id: String,
    pub organization_id: String,
    #[serde(default)]
    pub network_id: Option<String>,
    pub version: i64,
    pub content_hash: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshRecordingMeta {
    pub id: String,
    pub session_id: String,
    pub organization_id: String,
    #[serde(default)]
    pub network_id: String,
    #[serde(default)]
    pub recorder_endpoint_id: String,
    #[serde(default)]
    pub content_sha256: String,
    #[serde(default)]
    pub byte_size: u64,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub s3_key: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PeerMetric {
    pub network_id: String,
    pub from_endpoint_id: String,
    pub to_endpoint_id: String,
    #[serde(default)]
    pub latency_ms: Option<f64>,
    #[serde(default)]
    pub bytes_tx: u64,
    #[serde(default)]
    pub bytes_rx: u64,
    #[serde(default)]
    pub packet_loss_bps: Option<u32>,
    #[serde(default)]
    pub direct: Option<bool>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceEvent {
    pub id: i64,
    pub endpoint_id: String,
    #[serde(default)]
    pub organization_id: String,
    #[serde(default)]
    pub network_id: String,
    pub event: String,
    #[serde(default)]
    pub public_ip: Option<String>,
    #[serde(default)]
    pub at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubnetRoute {
    pub id: String,
    pub network_id: String,
    pub endpoint_id: String,
    pub cidr: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostnameRoute {
    pub id: String,
    pub network_id: String,
    pub endpoint_id: String,
    pub hostname: String,
    #[serde(default)]
    pub is_wildcard: bool,
    pub target_ip: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpDomain {
    pub id: String,
    pub organization_id: String,
    pub domain: String,
    #[serde(default)]
    pub edge_id: Option<String>,
    pub tls_mode: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub cert_valid_until: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InternalCa {
    pub id: String,
    pub organization_id: String,
    pub common_name: String,
    pub fingerprint: String,
    pub status: String,
    #[serde(default)]
    pub not_after: String,
    #[serde(default)]
    pub issued_certs: u64,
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
    #[serde(default)]
    pub recorded: bool,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshPolicy {
    pub id: String,
    pub organization_id: String,
    #[serde(default)]
    pub network_id: Option<String>,
    pub name: String,
    pub src: String,
    pub dst: String,
    #[serde(default)]
    pub allowed_users: Vec<String>,
    #[serde(default)]
    pub record_session: bool,
    #[serde(default)]
    pub recorder: Option<String>,
    #[serde(default)]
    pub enforce_recorder: bool,
    #[serde(default)]
    pub check_period_secs: Option<u64>,
    pub action: String,
    #[serde(default)]
    pub priority: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransfer {
    pub id: String,
    pub organization_id: String,
    pub sender_endpoint_id: String,
    pub receiver_endpoint_id: String,
    pub filename: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub blake3_hash: String,
    pub status: String,
    #[serde(default)]
    pub progress_pct: u8,
    #[serde(default)]
    pub bytes_transferred: u64,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagDefinition {
    pub id: String,
    pub organization_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub auto_approve: bool,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeGroupMember {
    pub endpoint_id: String,
    #[serde(default = "default_member_priority")]
    pub priority: i32,
}

const fn default_member_priority() -> i32 {
    100
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeGroup {
    pub id: String,
    pub organization_id: String,
    #[serde(default)]
    pub network_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub ha_enabled: bool,
    #[serde(default)]
    pub active_endpoint_id: Option<String>,
    #[serde(default)]
    pub endpoint_ids: Vec<String>,
    #[serde(default)]
    pub members: Vec<NodeGroupMember>,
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
    #[serde(default = "default_true")]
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
    #[serde(default)]
    pub evaluated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpUser {
    pub id: String,
    pub name: String,
    pub email: String,
    pub role: String,
    pub status: String,
    #[serde(default)]
    pub last_active_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpRole {
    pub id: String,
    pub organization_id: String,
    pub name: String,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpApiKey {
    pub id: String,
    pub organization_id: String,
    pub name: String,
    pub prefix: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub revoked_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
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
    #[serde(default)]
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
    #[serde(default)]
    pub src_posture: Option<String>,
    pub protocol: String,
    pub ports: String,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub order_index: i32,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicySimResult {
    pub allowed: bool,
    #[serde(default)]
    pub matched_rule: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DirectPeer {
    pub endpoint_id: String,
    pub hostname: String,
    pub ip: String,
    pub role: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub latency_ms: Option<f64>,
    #[serde(default)]
    pub last_seen: String,
    #[serde(default)]
    pub keep_alive: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectJoinRequest {
    pub peer_id: String,
    pub hostname: String,
    #[serde(default)]
    pub requested_at: String,
    #[serde(default)]
    pub invite_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectInvite {
    pub id: String,
    pub code: String,
    pub network: String,
    #[serde(default)]
    pub reusable: bool,
    #[serde(default)]
    pub require_approval: bool,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectFirewallRule {
    pub index: u32,
    pub direction: String,
    pub action: String,
    pub protocol: String,
    pub ports: String,
    pub peer: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DirectMesh {
    pub id: String,
    pub name: String,
    pub cidr: String,
    pub role: String,
    #[serde(default)]
    pub open_join: bool,
    #[serde(default)]
    pub local_ip: String,
    #[serde(default)]
    pub local_endpoint_id: String,
    #[serde(default)]
    pub data_plane_up: bool,
    #[serde(default)]
    pub peers: Vec<DirectPeer>,
    #[serde(default)]
    pub pending_requests: Vec<DirectJoinRequest>,
    #[serde(default)]
    pub invites: Vec<DirectInvite>,
    #[serde(default)]
    pub firewall_rules: Vec<DirectFirewallRule>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub sequence: u64,
    pub time: String,
    pub actor: String,
    #[serde(default)]
    pub actor_id: String,
    #[serde(default)]
    pub actor_ip: Option<String>,
    pub action: String,
    pub resource: String,
    #[serde(default)]
    pub target_type: String,
    #[serde(default)]
    pub target_id: String,
    pub outcome: String,
    #[serde(default)]
    pub severity_id: i32,
    #[serde(default)]
    pub status_id: i32,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub diff_before: Option<String>,
    #[serde(default)]
    pub diff_after: Option<String>,
    #[serde(default)]
    pub prev_entry_hash: String,
    #[serde(default)]
    pub entry_hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditVerifyResult {
    #[serde(default)]
    pub org: String,
    pub ok: bool,
    #[serde(default)]
    pub events_verified: u64,
    #[serde(default)]
    pub events_checked: u64,
    #[serde(default)]
    pub first_sequence: Option<u64>,
    #[serde(default)]
    pub last_sequence: Option<u64>,
    #[serde(default)]
    pub broken_at: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationResult {
    #[serde(default)]
    pub applied: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
    #[serde(default)]
    pub total: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshRecording {
    pub session_id: String,
    pub format: String,
    pub content: String,
    #[serde(default)]
    pub content_sha256: Option<String>,
    #[serde(default)]
    pub s3_key: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpLiveHealth {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub ws_connections: i64,
    #[serde(default)]
    pub listen_connected: bool,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub db_ok: bool,
    #[serde(default)]
    pub listen_ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpLiveMetrics {
    #[serde(default)]
    pub http_requests_total: u64,
    #[serde(default)]
    pub auth_failures_total: u64,
    #[serde(default)]
    pub devices_online: i64,
    #[serde(default)]
    pub ws_connected: i64,
    #[serde(default)]
    pub scraped: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidateNetworkResult {
    pub network_id: String,
    #[serde(default)]
    pub organization_id: String,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub device_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintedWarpToken {
    pub kind: String,
    #[serde(default)]
    pub label: String,
    pub token: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub control_url: Option<String>,
    #[serde(default)]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub edge_url: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub details: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarpOpsStatus {
    #[serde(default)]
    pub control_url: String,
    #[serde(default)]
    pub edge_domain: String,
    #[serde(default)]
    pub posture_enforcement: String,
    #[serde(default)]
    pub migrations_applied: u64,
    #[serde(default)]
    pub migrations_total: u64,
    #[serde(default)]
    pub last_audit_verified_at: Option<String>,
    #[serde(default)]
    pub last_audit_ok: bool,
    #[serde(default)]
    pub last_audit_events: u64,
    #[serde(default)]
    pub readyz: ReadyzInfo,
    #[serde(default)]
    pub live_health: Option<WarpLiveHealth>,
    #[serde(default)]
    pub live_metrics: Option<WarpLiveMetrics>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WarpSnapshot {
    #[serde(default)]
    pub stats: WarpStats,
    #[serde(default)]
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
    pub tunnel_rules: Vec<TunnelRoutingRule>,
    #[serde(default)]
    pub tunnel_request_logs: Vec<TunnelRequestLog>,
    #[serde(default)]
    pub serves: Vec<WarpServe>,
    #[serde(default)]
    pub serve_sessions: Vec<ServeSession>,
    #[serde(default)]
    pub subnet_routes: Vec<SubnetRoute>,
    #[serde(default)]
    pub hostname_routes: Vec<HostnameRoute>,
    #[serde(default)]
    pub domains: Vec<WarpDomain>,
    #[serde(default)]
    pub internal_cas: Vec<InternalCa>,
    #[serde(default)]
    pub internal_certificates: Vec<InternalCertificate>,
    #[serde(default)]
    pub ssh_sessions: Vec<SshSession>,
    #[serde(default)]
    pub ssh_recordings: Vec<SshRecordingMeta>,
    #[serde(default)]
    pub ssh_policies: Vec<SshPolicy>,
    #[serde(default)]
    pub transfers: Vec<FileTransfer>,
    #[serde(default)]
    pub tags: Vec<TagDefinition>,
    #[serde(default)]
    pub node_groups: Vec<NodeGroup>,
    #[serde(default)]
    pub posture_definitions: Vec<PostureDefinition>,
    #[serde(default)]
    pub posture_evaluations: Vec<PostureEvaluation>,
    #[serde(default)]
    pub users: Vec<WarpUser>,
    #[serde(default)]
    pub roles: Vec<WarpRole>,
    #[serde(default)]
    pub api_keys: Vec<WarpApiKey>,
    #[serde(default)]
    pub enrollment_tokens: Vec<WarpEnrollmentToken>,
    #[serde(default)]
    pub auth_tokens: Vec<WarpAuthToken>,
    #[serde(default)]
    pub policies: Vec<WarpPolicyRule>,
    #[serde(default)]
    pub policy_revisions: Vec<PolicyRevision>,
    #[serde(default)]
    pub audit_logs: Vec<AuditLogEntry>,
    #[serde(default)]
    pub direct_meshes: Vec<DirectMesh>,
    #[serde(default)]
    pub peer_metrics: Vec<PeerMetric>,
    #[serde(default)]
    pub presence_events: Vec<PresenceEvent>,
    #[serde(default)]
    pub edge_heartbeats: Vec<EdgeHeartbeat>,
    #[serde(default)]
    pub relay_heartbeats: Vec<RelayHeartbeat>,
    #[serde(default)]
    pub org_usage: Vec<OrgUsageMonthly>,
}

// --- Request DTOs ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateOrgReq {
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub quick_enroll: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateNetworkReq {
    pub org: String,
    pub name: String,
    pub cidr: String,
    #[serde(default = "default_mtu")]
    pub mtu: u32,
    #[serde(default = "default_allow")]
    pub default_action: String,
}

fn default_allow() -> String {
    "allow".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintEnrollTokenReq {
    #[serde(default)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceTagReq {
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceLabelReq {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceExitNodeReq {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceConsentReq {
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceExpiryReq {
    pub expires_in: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddSubnetRouteReq {
    pub network_id: String,
    pub endpoint_id: String,
    pub cidr: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddHostnameRouteReq {
    pub network_id: String,
    pub endpoint_id: String,
    pub hostname: String,
    #[serde(default)]
    pub is_wildcard: bool,
    pub target_ip: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTunnelReq {
    pub endpoint_id: String,
    pub local_port: u16,
    #[serde(default = "default_https")]
    pub protocol: String,
    pub subdomain: String,
    #[serde(default)]
    pub edge_id: Option<String>,
    #[serde(default)]
    pub basic_auth_user: Option<String>,
    #[serde(default)]
    pub ttl: Option<String>,
}

fn default_https() -> String {
    "https".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopTunnelReq {
    pub tunnel_id: String,
    #[serde(default)]
    pub endpoint_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddTunnelRuleReq {
    pub tunnel_id: String,
    #[serde(default = "default_path_kind")]
    pub kind: String,
    pub match_pattern: String,
    #[serde(default)]
    pub target_endpoint_id: Option<String>,
    pub target_port: u16,
    #[serde(default)]
    pub strip_prefix: bool,
}

fn default_path_kind() -> String {
    "path".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateServeReq {
    pub endpoint_id: String,
    pub local_port: u16,
    #[serde(default = "default_https")]
    pub protocol: String,
    pub internal_hostname: String,
    #[serde(default = "default_tags_mode")]
    pub access_mode: String,
    #[serde(default)]
    pub allowed_tags: Vec<String>,
}

fn default_tags_mode() -> String {
    "tags".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopServeReq {
    pub serve_id: String,
    #[serde(default)]
    pub endpoint_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KillSshReq {
    pub session_id: String,
    #[serde(default)]
    pub endpoint_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddSshPolicyReq {
    pub org: String,
    pub name: String,
    pub src: String,
    pub dst: String,
    #[serde(default)]
    pub allowed_users: Vec<String>,
    #[serde(default)]
    pub record_session: bool,
    #[serde(default)]
    pub recorder: Option<String>,
    #[serde(default)]
    pub enforce_recorder: bool,
    #[serde(default)]
    pub check_period_secs: Option<u64>,
    #[serde(default = "default_allow")]
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferActionReq {
    pub transfer_id: String,
    #[serde(default)]
    pub endpoint_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateEdgeReq {
    pub org: String,
    pub name: String,
    pub domain: String,
    #[serde(default = "default_region")]
    pub region: String,
    #[serde(default = "default_capacity")]
    pub capacity_limit: u32,
    #[serde(default = "default_ttl_mins")]
    pub ttl_minutes: u32,
}

fn default_region() -> String {
    "eu-central".to_owned()
}

const fn default_capacity() -> u32 {
    100
}

const fn default_ttl_mins() -> u32 {
    60
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintTtlReq {
    #[serde(default = "default_ttl_mins")]
    pub ttl_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddDomainReq {
    pub org: String,
    pub domain: String,
    #[serde(default)]
    pub edge_id: Option<String>,
    #[serde(default = "default_tls_mode")]
    pub tls_mode: String,
}

fn default_tls_mode() -> String {
    "wildcard_cert".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotateCaReq {
    pub org: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateRelayReq {
    #[serde(default)]
    pub org: Option<String>,
    pub name: String,
    pub url: String,
    #[serde(default = "default_region")]
    pub region: String,
    #[serde(default = "default_ttl_mins")]
    pub ttl_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddPolicyRuleReq {
    pub org: String,
    #[serde(default)]
    pub network_id: Option<String>,
    pub name: String,
    #[serde(default = "default_allow")]
    pub action: String,
    pub src: String,
    pub dst: String,
    #[serde(default = "default_any")]
    pub protocol: String,
    #[serde(default = "default_star")]
    pub ports: String,
    #[serde(default = "default_priority")]
    pub priority: i32,
}

fn default_any() -> String {
    "any".to_owned()
}

fn default_star() -> String {
    "*".to_owned()
}

const fn default_priority() -> i32 {
    200
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulatePolicyReq {
    pub src: String,
    pub dst: String,
    #[serde(default = "default_tcp")]
    pub protocol: String,
    #[serde(default = "default_https_port")]
    pub port: u16,
}

fn default_tcp() -> String {
    "tcp".to_owned()
}

const fn default_https_port() -> u16 {
    443
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddPostureDefReq {
    pub org: String,
    #[serde(default)]
    pub network_id: Option<String>,
    pub name: String,
    pub expression: String,
    #[serde(default = "default_warn_mode")]
    pub enforcement: String,
    #[serde(default)]
    pub remediation: String,
}

fn default_warn_mode() -> String {
    "warn".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPostureEnforcementReq {
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostureRecheckReq {
    pub endpoint_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddTagDefReq {
    pub org: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub auto_approve: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddNodeGroupReq {
    pub org: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub endpoint_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteUserReq {
    pub name: String,
    pub email: String,
    #[serde(default = "default_operator")]
    pub role: String,
}

fn default_operator() -> String {
    "operator".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetUserRoleReq {
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddRoleReq {
    pub org: String,
    pub name: String,
    #[serde(default = "default_role_pos")]
    pub position: i32,
    #[serde(default)]
    pub permissions: Vec<String>,
}

const fn default_role_pos() -> i32 {
    250
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateApiKeyReq {
    pub org: String,
    pub name: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default = "default_ttl_days")]
    pub ttl_days: u32,
}

const fn default_ttl_days() -> u32 {
    90
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyAuditReq {
    #[serde(default)]
    pub org: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateP2pMeshReq {
    pub name: String,
    pub cidr: String,
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub hostname: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinP2pMeshReq {
    pub invite_code: String,
    #[serde(default)]
    pub hostname: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintP2pInviteReq {
    #[serde(default = "default_24h")]
    pub expires: String,
    #[serde(default)]
    pub reusable: bool,
    #[serde(default)]
    pub require_approval: bool,
}

fn default_24h() -> String {
    "24h".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct P2pPeerActionReq {
    pub peer_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddP2pFirewallRuleReq {
    pub direction: String,
    pub action: String,
    pub protocol: String,
    #[serde(default = "default_star")]
    pub ports: String,
    #[serde(default = "default_star")]
    pub peer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveP2pFirewallRuleReq {
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeP2pReq {
    #[serde(default)]
    pub target_network_id: String,
}

// --- Shared Pure Helpers ---

pub fn is_valid_ipv4_cidr(raw: &str) -> bool {
    let Some((ip, prefix_str)) = raw.trim().split_once('/') else {
        return false;
    };
    let octets: Vec<&str> = ip.split('.').collect();
    if octets.len() != 4 {
        return false;
    }
    let ip_ok = octets.into_iter().all(|o| o.parse::<u8>().is_ok());
    let prefix_ok = prefix_str
        .parse::<u8>()
        .is_ok_and(|p| (8..=30).contains(&p));
    ip_ok && prefix_ok
}

pub fn cidr_usable_hosts(cidr: &str) -> u64 {
    let Some((ip, prefix_str)) = cidr.trim().split_once('/') else {
        return 0;
    };
    let octets: Vec<&str> = ip.split('.').collect();
    if octets.len() != 4 || !octets.into_iter().all(|o| o.parse::<u8>().is_ok()) {
        return 0;
    }
    let Ok(prefix) = prefix_str.parse::<u32>() else {
        return 0;
    };
    if prefix >= 31 {
        return 0;
    }
    (1u64 << (32 - prefix)).saturating_sub(2)
}

pub fn short_id(id: &str, len: usize) -> String {
    if id.chars().count() <= len {
        id.to_owned()
    } else {
        id.chars().take(len).collect()
    }
}

pub fn fmt_when(iso: Option<&str>) -> String {
    match iso {
        Some(s) if !s.is_empty() => s.chars().take(16).collect::<String>().replace('T', " "),
        _ => "—".to_owned(),
    }
}

pub fn build_enroll_command(control_url: &str, token: &str) -> String {
    format!("sudo warp enroll --control-url {control_url} --token {token}")
}

pub fn build_edge_register_command(control_url: &str, token: &str, domain: &str) -> String {
    format!(
        "warp edge register --control-url {control_url} --token {token} --cert /etc/warp/{domain}.crt --key /etc/warp/{domain}.key"
    )
}

pub fn build_relay_run_command(
    control_url: &str,
    token: &str,
    relay_url: &str,
    region: &str,
) -> String {
    format!(
        "warp relay run --control-url {control_url} --token {token} --relay-url {relay_url} --region {region}"
    )
}

pub fn build_p2p_join_command(invite_code: &str) -> String {
    format!("sudo warp join {invite_code}")
}

pub fn build_upgrade_command(control_url: &str, token: &str) -> String {
    format!("sudo warp upgrade-to-managed --control-url {control_url} --token {token}")
}

fn selector_matches(selector: &str, dev: &WarpDevice, groups: &[NodeGroup]) -> bool {
    let s = selector.trim().to_ascii_lowercase();
    if s.is_empty() || s == "*" {
        return true;
    }
    if let Some(tag) = s.strip_prefix("tag:") {
        return dev.tags.iter().any(|t| t.to_ascii_lowercase() == tag);
    }
    if let Some(gname) = s.strip_prefix("group:") {
        return groups
            .iter()
            .find(|g| g.name.to_ascii_lowercase() == gname)
            .is_some_and(|g| g.endpoint_ids.iter().any(|id| id == &dev.endpoint_id));
    }
    dev.name.to_ascii_lowercase() == s || dev.endpoint_id.to_ascii_lowercase().starts_with(&s)
}

fn port_matches(rule_ports: &str, port: u16) -> bool {
    let clean = rule_ports.trim();
    if clean.is_empty() || clean == "*" {
        return true;
    }
    for part in clean.split(',') {
        let p = part.trim();
        if let Some((lo_s, hi_s)) = p.split_once('-') {
            if let (Ok(lo), Ok(hi)) = (lo_s.trim().parse::<u16>(), hi_s.trim().parse::<u16>())
                && port >= lo
                && port <= hi
            {
                return true;
            }
        } else if p.parse::<u16>().is_ok_and(|single| single == port) {
            return true;
        }
    }
    false
}

/// Evaluates effective Warp policy precedence: org deny > network/org rules by priority > default_action.
pub fn simulate_policy(
    snap: &WarpSnapshot,
    src_endpoint_id: &str,
    dst_endpoint_id: &str,
    protocol: &str,
    port: u16,
) -> PolicySimResult {
    let src = snap
        .devices
        .iter()
        .find(|d| d.endpoint_id == src_endpoint_id);
    let dst = snap
        .devices
        .iter()
        .find(|d| d.endpoint_id == dst_endpoint_id);
    let (Some(src), Some(dst)) = (src, dst) else {
        return PolicySimResult {
            allowed: false,
            matched_rule: None,
            reason: "Select both source and destination devices.".to_owned(),
        };
    };
    if src.membership_status.as_deref() != Some("active")
        || dst.membership_status.as_deref() != Some("active")
    {
        return PolicySimResult {
            allowed: false,
            matched_rule: None,
            reason: "One or both devices are not active.".to_owned(),
        };
    }

    let mut applicable: Vec<&WarpPolicyRule> = snap
        .policies
        .iter()
        .filter(|r| {
            r.enabled
                && (r.network_id.is_none()
                    || r.network_id == dst.network_id
                    || r.network_id == src.network_id)
        })
        .collect();
    applicable.sort_by_key(|r| r.priority);

    let proto_lc = protocol.trim().to_ascii_lowercase();
    let matching: Vec<&WarpPolicyRule> = applicable
        .into_iter()
        .filter(|r| {
            selector_matches(&r.src, src, &snap.node_groups)
                && selector_matches(&r.dst, dst, &snap.node_groups)
                && (r.protocol.eq_ignore_ascii_case("any")
                    || r.protocol.to_ascii_lowercase() == proto_lc)
                && port_matches(&r.ports, port)
        })
        .collect();

    if let Some(org_deny) = matching
        .iter()
        .find(|r| r.network_id.is_none() && r.action.eq_ignore_ascii_case("deny"))
    {
        return PolicySimResult {
            allowed: false,
            matched_rule: Some(org_deny.name.clone()),
            reason: format!(
                "Blocked by org-wide deny rule \"{}\" (priority {}).",
                org_deny.name, org_deny.priority
            ),
        };
    }
    if let Some(first) = matching.first() {
        let allowed = first.action.eq_ignore_ascii_case("allow");
        return PolicySimResult {
            allowed,
            matched_rule: Some(first.name.clone()),
            reason: format!(
                "{} by rule \"{}\" ({} → {}, {}:{}).",
                if allowed { "Allowed" } else { "Denied" },
                first.name,
                first.src,
                first.dst,
                first.protocol,
                first.ports
            ),
        };
    }

    let net = dst
        .network_id
        .as_deref()
        .and_then(|nid| snap.networks.iter().find(|n| n.id == nid));
    let def = net
        .map(|n| {
            if n.default_action.is_empty() {
                "allow"
            } else {
                n.default_action.as_str()
            }
        })
        .unwrap_or("allow");
    let net_name = net.map(|n| n.name.as_str()).unwrap_or("default");
    PolicySimResult {
        allowed: def.eq_ignore_ascii_case("allow"),
        matched_rule: None,
        reason: format!(
            "No explicit rule matched; fell back to network \"{net_name}\" default policy ({def})."
        ),
    }
}

fn is_safe_export_host(raw: &str) -> bool {
    !raw.is_empty()
        && !raw.starts_with('-')
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_valid_ip(raw: &str) -> bool {
    raw.parse::<IpAddr>().is_ok()
}

pub fn build_hosts_export(snap: &WarpSnapshot) -> String {
    let mut lines = vec!["# Generated by warp.bresilla.com (Warp)".to_owned()];
    for d in &snap.devices {
        if let Some(ip) = d.assigned_ip.as_deref()
            && is_valid_ip(ip)
            && is_safe_export_host(&d.name)
        {
            lines.push(format!("{ip}\t{}.warp", d.name));
        }
    }
    for hr in &snap.hostname_routes {
        if hr.enabled && is_valid_ip(&hr.target_ip) && is_safe_export_host(&hr.hostname) {
            lines.push(format!("{}\t{}", hr.target_ip, hr.hostname));
        }
    }
    for m in &snap.direct_meshes {
        if !is_safe_export_host(&m.name) {
            continue;
        }
        for p in &m.peers {
            if is_valid_ip(&p.ip) && is_safe_export_host(&p.hostname) {
                lines.push(format!("{}\t{}.{}.p2p.warp", p.ip, p.hostname, m.name));
            }
        }
    }
    format!("{}\n", lines.join("\n"))
}

pub fn build_ssh_export(snap: &WarpSnapshot) -> String {
    let mut blocks = vec!["# Generated by warp.bresilla.com (Warp)".to_owned()];
    for d in &snap.devices {
        if let Some(ip) = d.assigned_ip.as_deref()
            && is_valid_ip(ip)
            && is_safe_export_host(&d.name)
        {
            blocks.push(format!(
                "Host {}.warp\n  HostName {ip}\n  User root\n",
                d.name
            ));
        }
    }
    for m in &snap.direct_meshes {
        if !is_safe_export_host(&m.name) {
            continue;
        }
        for p in &m.peers {
            if is_valid_ip(&p.ip) && is_safe_export_host(&p.hostname) {
                blocks.push(format!(
                    "Host {}.{}\n  HostName {}\n  User root\n",
                    p.hostname, m.name, p.ip
                ));
            }
        }
    }
    format!("{}\n", blocks.join("\n"))
}

pub fn build_audit_ndjson(logs: &[AuditLogEntry]) -> String {
    let mut out = String::new();
    for entry in logs {
        if let Ok(line) = serde_json::to_string(entry) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

fn parse_ipv4_u32(raw: &str) -> Option<u32> {
    let mut parts = raw.trim().split('.');
    let a: u32 = parts.next()?.parse::<u8>().ok()? as u32;
    let b: u32 = parts.next()?.parse::<u8>().ok()? as u32;
    let c: u32 = parts.next()?.parse::<u8>().ok()? as u32;
    let d: u32 = parts.next()?.parse::<u8>().ok()? as u32;
    if parts.next().is_some() {
        return None;
    }
    Some((a << 24) | (b << 16) | (c << 8) | d)
}

fn format_ipv4_u32(ip: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        (ip >> 24) & 0xff,
        (ip >> 16) & 0xff,
        (ip >> 8) & 0xff,
        ip & 0xff
    )
}

/// Computes the next unallocated host IPv4 address within `cidr` (skipping network, gateway `.1`, and broadcast).
pub fn next_free_ipv4(cidr: &str, used_ips: &[String]) -> Option<String> {
    let (ip_str, prefix_str) = cidr.trim().split_once('/')?;
    let base = parse_ipv4_u32(ip_str)?;
    let prefix: u32 = prefix_str.parse().ok()?;
    if !(8..=30).contains(&prefix) {
        return None;
    }
    let mask = !0u32 << (32 - prefix);
    let network = base & mask;
    let broadcast = network | !mask;
    let used: std::collections::HashSet<u32> =
        used_ips.iter().filter_map(|s| parse_ipv4_u32(s)).collect();
    let start = network.saturating_add(1);
    let end = broadcast.saturating_sub(1);
    let mut cur = start;
    while cur <= end {
        if !used.contains(&cur) {
            return Some(format_ipv4_u32(cur));
        }
        cur = cur.saturating_add(1);
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsciicastHeader {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub timestamp: Option<i64>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsciicastLine {
    pub time_secs: f64,
    pub stream: String,
    pub text: String,
}

fn strip_ansi(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else if ch == '\r' {
            continue;
        } else if ch == '\t' || ch == '\n' || !ch.is_control() {
            out.push(ch);
        }
    }
    out
}

/// Parses an asciicast-v2 NDJSON recording into header metadata and clean timestamped transcript lines.
pub fn parse_asciicast_v2(raw: &str) -> (Option<AsciicastHeader>, Vec<AsciicastLine>) {
    let mut header = None;
    let mut lines: Vec<AsciicastLine> = Vec::new();
    let mut cur_buf = String::new();
    let mut cur_time = 0.0f64;
    let mut cur_stream = "o".to_owned();

    let flush = |buf: &mut String, time: f64, stream: &str, out: &mut Vec<AsciicastLine>| {
        if !buf.is_empty() {
            out.push(AsciicastLine {
                time_secs: time,
                stream: stream.to_owned(),
                text: std::mem::take(buf),
            });
        }
    };

    for (idx, raw_line) in raw.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if idx == 0 && val.is_object() {
            header = Some(AsciicastHeader {
                version: val.get("version").and_then(|v| v.as_u64()).unwrap_or(2) as u32,
                width: val.get("width").and_then(|v| v.as_u64()).unwrap_or(80) as u32,
                height: val.get("height").and_then(|v| v.as_u64()).unwrap_or(24) as u32,
                timestamp: val.get("timestamp").and_then(|v| v.as_i64()),
                title: val.get("title").and_then(|v| v.as_str()).map(str::to_owned),
            });
            continue;
        }
        let Some(arr) = val.as_array() else {
            continue;
        };
        if arr.len() < 3 {
            continue;
        }
        let t = arr[0].as_f64().unwrap_or(0.0);
        let st = arr[1].as_str().unwrap_or("o");
        let data = arr[2].as_str().unwrap_or("");
        let clean = strip_ansi(data);
        if clean.is_empty() {
            continue;
        }
        if cur_buf.is_empty() {
            cur_time = t;
            cur_stream = st.to_owned();
        } else if cur_stream != st {
            flush(&mut cur_buf, cur_time, &cur_stream, &mut lines);
            cur_time = t;
            cur_stream = st.to_owned();
        }
        let mut parts = clean.split('\n').peekable();
        while let Some(seg) = parts.next() {
            cur_buf.push_str(seg);
            if parts.peek().is_some() {
                flush(&mut cur_buf, cur_time, &cur_stream, &mut lines);
                cur_time = t;
            }
        }
    }
    flush(&mut cur_buf, cur_time, &cur_stream, &mut lines);
    (header, lines)
}

pub fn format_cast_time(secs: f64) -> String {
    let total = secs.max(0.0);
    let mins = (total / 60.0).floor() as u64;
    let rem = total - (mins as f64) * 60.0;
    format!("{mins:02}:{rem:04.1}")
}

/// Generates a declarative `/etc/warp/agent.json` document.
pub fn build_agent_json(
    control_url: &str,
    serves: &[WarpServe],
    dns_records: &[HostnameRoute],
) -> String {
    let serves_json: Vec<serde_json::Value> = serves
        .iter()
        .map(|s| {
            serde_json::json!({
                "hostname": s.internal_hostname,
                "port": s.local_port,
                "protocol": s.protocol,
                "access_mode": s.access_mode,
                "allowed_tags": s.allowed_tags,
            })
        })
        .collect();
    let dns_json: Vec<serde_json::Value> = dns_records
        .iter()
        .filter(|r| r.enabled)
        .map(|r| {
            serde_json::json!({
                "hostname": r.hostname,
                "target_ip": r.target_ip,
                "wildcard": r.is_wildcard,
            })
        })
        .collect();
    let doc = serde_json::json!({
        "control_url": control_url,
        "serves": serves_json,
        "dns_records": dns_json,
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned())
}

/// Generates a NixOS `services.warp.agent` module snippet.
pub fn build_nixos_agent_config(
    control_url: &str,
    serves: &[WarpServe],
    dns_records: &[HostnameRoute],
) -> String {
    let mut out = String::new();
    out.push_str("services.warp.agent = {\n");
    out.push_str("  enable = true;\n");
    out.push_str(&format!("  controlUrl = \"{control_url}\";\n"));
    out.push_str("  enrollmentTokenFile = \"/run/secrets/warp-enroll-token\";\n");
    if !serves.is_empty() {
        out.push_str("  serves = [\n");
        for s in serves {
            let tags: Vec<String> = s.allowed_tags.iter().map(|t| format!("\"{t}\"")).collect();
            out.push_str(&format!(
                "    {{ hostname = \"{}\"; port = {}; protocol = \"{}\"; accessMode = \"{}\"; allowedTags = [ {} ]; }}\n",
                s.internal_hostname,
                s.local_port,
                s.protocol,
                s.access_mode,
                tags.join(" "),
            ));
        }
        out.push_str("  ];\n");
    }
    let active_dns: Vec<_> = dns_records.iter().filter(|r| r.enabled).collect();
    if !active_dns.is_empty() {
        out.push_str("  dnsRecords = [\n");
        for r in active_dns {
            out.push_str(&format!(
                "    {{ hostname = \"{}\"; targetIp = \"{}\"; wildcard = {}; }}\n",
                r.hostname, r.target_ip, r.is_wildcard,
            ));
        }
        out.push_str("  ];\n");
    }
    out.push_str("};\n");
    out
}

/// Generates a platform-specific Quick-Enroll command targeting `control_url`.
pub fn build_quick_enroll_script(platform: &str, control_url: &str, token: &str) -> String {
    let tok = if token.trim().is_empty() {
        "<ENROLLMENT_TOKEN>"
    } else {
        token.trim()
    };
    match platform {
        "nixos" => format!(
            "# 1. Place token in /run/secrets/warp-enroll-token (mode 0400)\n\
             # 2. Add to configuration.nix:\n\
             services.warp.agent = {{\n  \
               enable = true;\n  \
               controlUrl = \"{control_url}\";\n  \
               enrollmentTokenFile = \"/run/secrets/warp-enroll-token\";\n\
             }};\n\
             # Or enroll imperatively:\n\
             sudo warp enroll --control-url {control_url} --token {tok}"
        ),
        "macos" => format!(
            "brew install servworks/tap/warp\n\
             sudo warp enroll --control-url {control_url} --token {tok}\n\
             sudo warp service install && sudo warp service start"
        ),
        "docker" => format!(
            "docker run -d --name warp-agent --restart unless-stopped \\\n  \
             --cap-add NET_ADMIN --device /dev/net/tun \\\n  \
             -v warp-state:/var/lib/warp \\\n  \
             -e WARP_CONTROL_URL={control_url} \\\n  \
             -e WARP_ENROLL_TOKEN={tok} \\\n  \
             ghcr.io/servworks/warp:latest agent"
        ),
        _ => format!(
            "curl -fsSL {control_url}/install.sh | sh\n\
             sudo warp enroll --control-url {control_url} --token {tok}\n\
             sudo warp service install && sudo warp service start"
        ),
    }
}

/// Generates a `warp edge run` CLI command with optional Forward-Auth and PQ JWKS verification flags.
#[allow(clippy::too_many_arguments)]
pub fn build_edge_forward_auth_cmd(
    control_url: &str,
    domain: &str,
    forward_auth_url: &str,
    copy_headers: &str,
    login_redirect: &str,
    secret_file: &str,
    jwks_url: &str,
    jwks_issuer: &str,
    jwks_audience: &str,
) -> String {
    let mut parts = vec![
        "warp edge run".to_owned(),
        format!("--control-url {control_url}"),
        format!("--cert /etc/warp/{domain}.crt"),
        format!("--key /etc/warp/{domain}.key"),
    ];
    if !forward_auth_url.trim().is_empty() {
        parts.push(format!("--forward-auth-url {}", forward_auth_url.trim()));
        if !copy_headers.trim().is_empty() {
            parts.push(format!(
                "--forward-auth-copy-headers \"{}\"",
                copy_headers.trim()
            ));
        }
        if !login_redirect.trim().is_empty() {
            parts.push(format!(
                "--forward-auth-login-redirect {}",
                login_redirect.trim()
            ));
        }
        if !secret_file.trim().is_empty() {
            parts.push(format!("--forward-auth-secret-file {}", secret_file.trim()));
        }
    }
    if !jwks_url.trim().is_empty() {
        parts.push(format!("--jwks-url {}", jwks_url.trim()));
        if !jwks_issuer.trim().is_empty() {
            parts.push(format!("--jwks-issuer {}", jwks_issuer.trim()));
        }
        if !jwks_audience.trim().is_empty() {
            parts.push(format!("--jwks-audience {}", jwks_audience.trim()));
        }
    }
    parts.join(" \\\n  ")
}

pub fn format_month_ym(month: i64) -> String {
    if month >= 190001 {
        let y = month / 100;
        let m = month % 100;
        format!("{y:04}-{m:02}")
    } else {
        month.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidr_math_and_validation() {
        assert!(is_valid_ipv4_cidr("10.70.0.0/24"));
        assert!(is_valid_ipv4_cidr("10.0.0.0/8"));
        assert!(!is_valid_ipv4_cidr("10.70.0.0/32"));
        assert!(!is_valid_ipv4_cidr("999.0.0.0/24"));
        assert_eq!(cidr_usable_hosts("10.70.0.0/24"), 254);
        assert_eq!(cidr_usable_hosts("10.70.0.0/16"), 65534);
        assert_eq!(cidr_usable_hosts("10.70.0.0/30"), 2);
        assert_eq!(cidr_usable_hosts("10.70.0.0/31"), 0);
        assert_eq!(cidr_usable_hosts("invalid"), 0);
    }

    #[test]
    fn policy_simulation_precedence() {
        let mut snap = WarpSnapshot::default();
        snap.networks.push(WarpNetwork {
            id: "n1".into(),
            organization_id: "o1".into(),
            name: "core".into(),
            cidr: "10.70.0.0/24".into(),
            default_action: "deny".into(),
            ..Default::default()
        });
        snap.devices.push(WarpDevice {
            endpoint_id: "ep1".into(),
            organization_id: "o1".into(),
            name: "admin-box".into(),
            network_id: Some("n1".into()),
            membership_status: Some("active".into()),
            tags: vec!["admin".into()],
            ..Default::default()
        });
        snap.devices.push(WarpDevice {
            endpoint_id: "ep2".into(),
            organization_id: "o1".into(),
            name: "db-box".into(),
            network_id: Some("n1".into()),
            membership_status: Some("active".into()),
            tags: vec!["storage".into()],
            ..Default::default()
        });
        snap.policies.push(WarpPolicyRule {
            id: "p1".into(),
            organization_id: "o1".into(),
            network_id: Some("n1".into()),
            name: "allow-admin".into(),
            action: "allow".into(),
            src: "tag:admin".into(),
            dst: "tag:storage".into(),
            protocol: "tcp".into(),
            ports: "443,5430-5440".into(),
            priority: 10,
            enabled: true,
            ..Default::default()
        });

        let ok = simulate_policy(&snap, "ep1", "ep2", "tcp", 5432);
        assert!(ok.allowed);
        assert_eq!(ok.matched_rule.as_deref(), Some("allow-admin"));

        let fallback = simulate_policy(&snap, "ep1", "ep2", "tcp", 22);
        assert!(!fallback.allowed);
        assert!(fallback.matched_rule.is_none());

        snap.policies.push(WarpPolicyRule {
            id: "p-org-deny".into(),
            organization_id: "o1".into(),
            network_id: None,
            name: "org-block".into(),
            action: "deny".into(),
            src: "*".into(),
            dst: "tag:storage".into(),
            protocol: "any".into(),
            ports: "*".into(),
            priority: 999,
            enabled: true,
            ..Default::default()
        });
        let blocked = simulate_policy(&snap, "ep1", "ep2", "tcp", 5432);
        assert!(!blocked.allowed);
        assert_eq!(blocked.matched_rule.as_deref(), Some("org-block"));
    }

    #[test]
    fn exports_sanitize_hosts_and_ips() {
        let mut snap = WarpSnapshot::default();
        snap.devices.push(WarpDevice {
            endpoint_id: "e1".into(),
            name: "hive".into(),
            assigned_ip: Some("10.70.0.2".into()),
            ..Default::default()
        });
        snap.devices.push(WarpDevice {
            endpoint_id: "e2".into(),
            name: "evil\nProxyCommand id".into(),
            assigned_ip: Some("10.70.0.3".into()),
            ..Default::default()
        });
        snap.hostname_routes.push(HostnameRoute {
            id: "h1".into(),
            network_id: "n1".into(),
            endpoint_id: "e1".into(),
            hostname: "db.internal.warp".into(),
            target_ip: "10.70.0.10".into(),
            enabled: true,
            ..Default::default()
        });
        let hosts = build_hosts_export(&snap);
        assert!(hosts.contains("10.70.0.2\thive.warp"));
        assert!(hosts.contains("10.70.0.10\tdb.internal.warp"));
        assert!(!hosts.contains("ProxyCommand"));

        let ssh = build_ssh_export(&snap);
        assert!(ssh.contains("Host hive.warp"));
        assert!(!ssh.contains("ProxyCommand"));
    }

    #[test]
    fn next_free_ip_and_asciicast_parser_work() {
        let used = vec!["10.70.0.1".to_owned(), "10.70.0.2".to_owned()];
        assert_eq!(
            next_free_ipv4("10.70.0.0/24", &used).as_deref(),
            Some("10.70.0.3")
        );
        assert_eq!(next_free_ipv4("10.70.0.0/30", &used), None);

        let cast = "{\"version\":2,\"width\":120,\"height\":40,\"title\":\"ssh hive\"}\n\
                    [0.12, \"o\", \"\\u001b[32mroot@hive:~#\\u001b[0m ls -la\\r\\n\"]\n\
                    [0.45, \"o\", \"total 8\\r\\n\"]\n";
        let (hdr, lines) = parse_asciicast_v2(cast);
        assert_eq!(hdr.unwrap().width, 120);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "root@hive:~# ls -la");
        assert_eq!(lines[1].text, "total 8");

        let cfg_json = build_agent_json("https://warp.bresilla.com", &[], &[]);
        assert!(cfg_json.contains("https://warp.bresilla.com"));
        let nix_cfg = build_nixos_agent_config("https://warp.bresilla.com", &[], &[]);
        assert!(nix_cfg.contains("services.warp.agent"));
        let cmd = build_edge_forward_auth_cmd(
            "https://warp.bresilla.com",
            "edge.bresilla.com",
            "https://gate.bresilla.com/oauth2/auth",
            "X-Forwarded-Preferred-Username,X-Forwarded-Groups",
            "https://gate.bresilla.com/oauth2/start",
            "",
            "https://gate.bresilla.com/.well-known/servworks-pq-jwks.json",
            "https://gate.bresilla.com",
            "warp",
        );
        assert!(cmd.contains("--forward-auth-url"));
        assert!(cmd.contains("--jwks-url"));
    }
}

//! DTOs and actions for the `gate` (identity, Kanidm, PQ tokens, revocations & policies) app.

use halo_protocol::{ReadyzInfo, SshKeyItem};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonSession {
    pub id: String,
    pub label: String,
    pub issued_at: String,
    #[serde(default)]
    pub expiry: Option<String>,
    #[serde(default)]
    pub scope: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdPerson {
    pub uuid: String,
    pub name: String,
    pub spn: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_name: Option<String>,
    #[serde(default)]
    pub mail: Vec<String>,
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub ssh_keys: Vec<SshKeyItem>,
    #[serde(default)]
    pub credential_type: String,
    #[serde(default)]
    pub passkey_count: u32,
    #[serde(default)]
    pub expired_at: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub sessions: Vec<PersonSession>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdGroup {
    pub uuid: String,
    pub name: String,
    pub spn: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub account_policy_enabled: bool,
    #[serde(default)]
    pub credential_type_minimum: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuth2Client {
    pub uuid: String,
    pub name: String,
    pub display_name: String,
    #[serde(default)]
    pub origin_landing: String,
    #[serde(default)]
    pub origin_url: String,
    #[serde(default)]
    pub redirect_urls: Vec<String>,
    #[serde(default)]
    pub pkce_enabled: bool,
    #[serde(default)]
    pub legacy_crypto: bool,
    #[serde(default)]
    pub prefer_short_username: bool,
    #[serde(default)]
    pub scope_maps: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub claim_maps: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceAccountToken {
    pub id: String,
    pub label: String,
    pub read_write: bool,
    pub issued_at: String,
    #[serde(default)]
    pub expiry: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdServiceAccount {
    pub uuid: String,
    pub name: String,
    pub spn: String,
    pub display_name: String,
    #[serde(default)]
    pub managed_by: String,
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub valid_until: Option<String>,
    #[serde(default)]
    pub tokens: Vec<ServiceAccountToken>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecycledObject {
    pub uuid: String,
    pub name: String,
    #[serde(default)]
    pub classes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdDomainInfo {
    pub domain: String,
    pub display_name: String,
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub level: u32,
    #[serde(default)]
    pub kanidm_url: String,
    #[serde(default)]
    pub public_origin: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateTokenEntry {
    pub jti: String,
    pub sub: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub alg: String,
    #[serde(default)]
    pub audiences: Vec<String>,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub expires_at: i64,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub revoked_at: Option<i64>,
}

impl GateTokenEntry {
    pub fn is_revoked(&self) -> bool {
        self.revoked || self.revoked_at.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateRevocationEntry {
    pub jti: String,
    #[serde(default)]
    pub sub: Option<String>,
    pub revoked_at: i64,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GateGroupPolicy {
    pub group: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub audiences: Vec<String>,
    #[serde(default)]
    pub claims: serde_json::Value,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateJwksKey {
    pub kid: String,
    pub alg: String,
    #[serde(default)]
    pub kty: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub public_key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateJwksDoc {
    #[serde(default)]
    pub issuer: Option<String>,
    #[serde(default)]
    pub algorithms: Vec<String>,
    #[serde(default)]
    pub mldsa65_public_key: Option<String>,
    #[serde(default)]
    pub keys: Vec<GateJwksKey>,
    #[serde(default)]
    pub raw_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateMetrics {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub auth_ok_total: u64,
    #[serde(default)]
    pub auth_denied_total: u64,
    #[serde(default)]
    pub tokens_minted_total: u64,
    #[serde(default)]
    pub tokens_revoked_total: u64,
    #[serde(default)]
    pub forward_auth_ok_total: u64,
    #[serde(default)]
    pub forward_auth_denied_total: u64,
    #[serde(default)]
    pub kanidm_proxied_total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GateSnapshot {
    pub domain: IdDomainInfo,
    pub readyz: ReadyzInfo,
    #[serde(default)]
    pub jwks_keys: Vec<GateJwksKey>,
    #[serde(default)]
    pub jwks: GateJwksDoc,
    #[serde(default)]
    pub metrics: GateMetrics,
    #[serde(default)]
    pub persons: Vec<IdPerson>,
    #[serde(default)]
    pub groups: Vec<IdGroup>,
    #[serde(default)]
    pub oauth2_clients: Vec<OAuth2Client>,
    #[serde(default)]
    pub service_accounts: Vec<IdServiceAccount>,
    #[serde(default)]
    pub tokens: Vec<GateTokenEntry>,
    #[serde(default)]
    pub revocations: Vec<GateRevocationEntry>,
    #[serde(default)]
    pub policies: Vec<GateGroupPolicy>,
    #[serde(default)]
    pub recycle_bin: Vec<RecycledObject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedGateToken {
    pub jti: String,
    pub token: String,
    pub sub: String,
    pub alg: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePersonReq {
    pub name: String,
    pub display_name: String,
    #[serde(default)]
    pub mail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePersonReq {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub legal_name: Option<String>,
    #[serde(default)]
    pub mail: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResetTokenReq {
    #[serde(default)]
    pub ttl_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonSshKeyReq {
    pub tag: String,
    pub pubkey: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateGroupReq {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateGateTokenReq {
    pub sub: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub ttl_seconds: Option<u64>,
    #[serde(default)]
    pub alg: Option<String>,
    #[serde(default)]
    pub audiences: Vec<String>,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub claims: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenExchangeReq {
    pub subject_token: String,
    pub audience: String,
    #[serde(default)]
    pub ttl_seconds: Option<u64>,
    #[serde(default)]
    pub alg: Option<String>,
    #[serde(default)]
    pub claims: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenExchangeResp {
    pub token: String,
    pub jti: String,
    pub sub: String,
    pub alg: String,
    #[serde(default)]
    pub audiences: Vec<String>,
    #[serde(default)]
    pub expires_at: i64,
    #[serde(default)]
    pub expires_in: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpsertPolicyReq {
    pub group: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub audiences: Vec<String>,
    #[serde(default)]
    pub claims: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddRedirectUrlReq {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuth2ScopeMapReq {
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuth2ClaimMapReq {
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedSecretResp {
    pub label: String,
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMemberReq {
    pub member: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateGroupReq {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub credential_type_minimum: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateOAuth2Req {
    pub name: String,
    pub display_name: String,
    pub origin_landing: String,
    #[serde(default)]
    pub public: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToggleFlagReq {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSaReq {
    pub name: String,
    pub display_name: String,
    #[serde(default)]
    pub managed_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSaTokenReq {
    pub label: String,
    #[serde(default)]
    pub read_write: bool,
    #[serde(default)]
    pub expiry_days: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainDisplayNameReq {
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviveReq {
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateSshKeyItem {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddGateSshKeyReq {
    pub name: String,
    pub public_key: String,
    #[serde(default)]
    pub audiences: Option<Vec<String>>,
    #[serde(default)]
    pub claims: Option<serde_json::Value>,
}

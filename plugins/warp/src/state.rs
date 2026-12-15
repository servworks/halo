//! Pure Rust state store for the `warp` mesh, tunnels, SSH, posture, tokens, and audit plugin.

use crate::protocol::{
    AddDomainReq, AddHostnameRouteReq, AddNodeGroupReq, AddP2pFirewallRuleReq, AddPolicyRuleReq,
    AddPostureDefReq, AddRoleReq, AddSshPolicyReq, AddSubnetRouteReq, AddTagDefReq,
    AddTunnelRuleReq, AuditVerifyResult, CreateApiKeyReq, CreateEdgeReq, CreateNetworkReq,
    CreateOrgReq, CreateP2pMeshReq, CreateRelayReq, CreateServeReq, CreateTunnelReq,
    DeviceConsentReq, DeviceExitNodeReq, DeviceExpiryReq, DeviceLabelReq, DeviceTagReq,
    InviteUserReq, JoinP2pMeshReq, KillSshReq, MigrationResult, MintEnrollTokenReq,
    MintP2pInviteReq, MintServiceTokenReq, MintTtlReq, MintedWarpToken, P2pPeerActionReq,
    PolicySimResult, PostureRecheckReq, RemoveP2pFirewallRuleReq, RotateCaReq,
    SetPostureEnforcementReq, SetUserRoleReq, SimulatePolicyReq, SshRecording, StopServeReq,
    StopTunnelReq, TransferActionReq, UpgradeP2pReq, ValidateNetworkResult, VerifyAuditReq,
    WarpDevice, WarpSnapshot,
};
use halo_core::{HaloTransport, HaloTransportExt};
use halo_protocol::{ActionResult, UiError, routes::encode_segment};

#[derive(Debug, Clone, Default, PartialEq)]
pub enum LoadState<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Error(UiError),
}

impl<T> LoadState<T> {
    pub fn data(&self) -> Option<&T> {
        match self {
            Self::Ready(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct WarpStore {
    pub snapshot: LoadState<WarpSnapshot>,
    pub refresh_failed: bool,
    pub device_filter: String,
    pub device_network: String,
    pub search_query: String,
    pub last_minted: Option<MintedWarpToken>,
    pub audit_verify: Option<AuditVerifyResult>,
    pub active_recording: Option<SshRecording>,
    pub policy_sim: Option<PolicySimResult>,
    pub last_migration: Option<MigrationResult>,
    pub last_network_validation: Option<ValidateNetworkResult>,
}

impl WarpStore {
    pub fn filtered_devices(&self) -> Vec<&WarpDevice> {
        let Some(snap) = self.snapshot.data() else {
            return Vec::new();
        };
        let f = self.device_filter.trim().to_ascii_lowercase();
        let net = self.device_network.trim();
        let q = self.search_query.trim().to_ascii_lowercase();
        snap.devices
            .iter()
            .filter(|d| {
                if !net.is_empty() && d.network_id.as_deref() != Some(net) {
                    return false;
                }
                let st = d.membership_status.as_deref();
                let state_ok = match f.as_str() {
                    "" | "all" => true,
                    "online" => d.agent_connected && st != Some("suspended"),
                    "pending" => st == Some("pending"),
                    "suspended" => st == Some("suspended"),
                    "offline" => {
                        !d.agent_connected && st != Some("pending") && st != Some("suspended")
                    }
                    other => st.is_some_and(|s| s.eq_ignore_ascii_case(other)),
                };
                if !state_ok {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                d.name.to_ascii_lowercase().contains(&q)
                    || d.endpoint_id.to_ascii_lowercase().contains(&q)
                    || d.assigned_ip
                        .as_deref()
                        .is_some_and(|ip| ip.to_ascii_lowercase().contains(&q))
                    || d.tenant_ipv6.to_ascii_lowercase().contains(&q)
                    || d.tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
            })
            .collect()
    }

    pub async fn refresh<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        let had_data = matches!(self.snapshot, LoadState::Ready(_));
        if !had_data {
            self.snapshot = LoadState::Loading;
        }
        let result = api.get_json::<WarpSnapshot>("/bff/v1/warp/snapshot").await;
        self.refresh_failed = result.is_err();
        match result {
            Ok(snap) => self.snapshot = LoadState::Ready(snap),
            Err(err) => {
                if !had_data {
                    self.snapshot = LoadState::Error(err);
                }
            }
        }
    }

    // --- Organizations & Networks ---

    pub async fn create_org<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateOrgReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/orgs", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_org<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/orgs/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_network<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateNetworkReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/networks", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_network<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/networks/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn validate_network<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ValidateNetworkResult, UiError> {
        let path = format!("/bff/v1/warp/networks/{}/validate", encode_segment(id));
        let res: ValidateNetworkResult = api.post_empty(&path).await?;
        self.last_network_validation = Some(res.clone());
        Ok(res)
    }

    // --- Tokens ---

    pub async fn mint_enroll_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: MintEnrollTokenReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted: MintedWarpToken = api.post_json("/bff/v1/warp/enroll-tokens", &req).await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    pub async fn revoke_enroll_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        hash: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/enroll-tokens/{}", encode_segment(hash));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn mint_service_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: MintServiceTokenReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted: MintedWarpToken = api.post_json("/bff/v1/warp/service-tokens", &req).await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    // --- Devices ---

    pub async fn approve_device<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/approve",
            encode_segment(endpoint_id)
        );
        let res: ActionResult = api.post_empty(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn suspend_device<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/suspend",
            encode_segment(endpoint_id)
        );
        let res: ActionResult = api.post_empty(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_device<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/devices/{}", encode_segment(endpoint_id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_device_tag<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
        tag: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/devices/{}/tags", encode_segment(endpoint_id));
        let res: ActionResult = api.post_json(&path, &DeviceTagReq { tag }).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn remove_device_tag<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
        tag: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/tags/{}",
            encode_segment(endpoint_id),
            encode_segment(tag)
        );
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn set_device_label<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
        key: String,
        value: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/labels",
            encode_segment(endpoint_id)
        );
        let res: ActionResult = api.post_json(&path, &DeviceLabelReq { key, value }).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_device_label<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
        key: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/labels/{}",
            encode_segment(endpoint_id),
            encode_segment(key)
        );
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn set_exit_node<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
        enabled: bool,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/exit-node",
            encode_segment(endpoint_id)
        );
        let res: ActionResult = api.post_json(&path, &DeviceExitNodeReq { enabled }).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn set_send_consent<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
        mode: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/consent",
            encode_segment(endpoint_id)
        );
        let res: ActionResult = api.post_json(&path, &DeviceConsentReq { mode }).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn set_device_expiry<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        endpoint_id: &str,
        expires_in: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/warp/devices/{}/expiry",
            encode_segment(endpoint_id)
        );
        let res: ActionResult = api
            .patch_json(&path, &DeviceExpiryReq { expires_in })
            .await?;
        self.refresh(api).await;
        Ok(res)
    }

    // --- Routes ---

    pub async fn add_subnet_route<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddSubnetRouteReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/routes/subnet", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_subnet_route<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/routes/subnet/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_hostname_route<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddHostnameRouteReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/routes/hostname", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_hostname_route<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/routes/hostname/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    // --- Expose ---

    pub async fn create_tunnel<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateTunnelReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/tunnels", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn stop_tunnel<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: StopTunnelReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/tunnels/stop", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_tunnel_rule<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddTunnelRuleReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/tunnels/rules", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_tunnel_rule<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/tunnels/rules/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_serve<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateServeReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/serves", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn stop_serve<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: StopServeReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/serves/stop", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn kill_ssh<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: KillSshReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/ssh/kill", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn load_ssh_recording<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        session_id: &str,
    ) -> Result<SshRecording, UiError> {
        let url = format!("/bff/v1/warp/ssh/{}/recording", encode_segment(session_id));
        let rec: SshRecording = api.get_json(&url).await?;
        self.active_recording = Some(rec.clone());
        Ok(rec)
    }

    pub async fn add_ssh_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddSshPolicyReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/ssh/policies", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_ssh_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/ssh/policies/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn accept_transfer<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: TransferActionReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/transfers/accept", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn reject_transfer<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: TransferActionReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/transfers/reject", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    // --- Edges, Domains, CA, Relays ---

    pub async fn create_edge<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateEdgeReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted: MintedWarpToken = api.post_json("/bff/v1/warp/edges", &req).await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    pub async fn mint_edge_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
        ttl_minutes: u32,
    ) -> Result<MintedWarpToken, UiError> {
        let path = format!("/bff/v1/warp/edges/{}/token", encode_segment(id));
        let minted: MintedWarpToken = api.post_json(&path, &MintTtlReq { ttl_minutes }).await?;
        self.last_minted = Some(minted.clone());
        Ok(minted)
    }

    pub async fn delete_edge<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/edges/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_domain<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddDomainReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/domains", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_domain<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/domains/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn rotate_ca<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: String,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api
            .post_json("/bff/v1/warp/ca/rotate", &RotateCaReq { org })
            .await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_relay<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateRelayReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted: MintedWarpToken = api.post_json("/bff/v1/warp/relays", &req).await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    pub async fn mint_relay_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
        ttl_minutes: u32,
    ) -> Result<MintedWarpToken, UiError> {
        let path = format!("/bff/v1/warp/relays/{}/token", encode_segment(id));
        let minted: MintedWarpToken = api.post_json(&path, &MintTtlReq { ttl_minutes }).await?;
        self.last_minted = Some(minted.clone());
        Ok(minted)
    }

    pub async fn delete_relay<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/relays/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    // --- Security ---

    pub async fn add_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddPolicyRuleReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/policies", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/policies/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn simulate_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: SimulatePolicyReq,
    ) -> Result<PolicySimResult, UiError> {
        let res: PolicySimResult = api
            .post_json("/bff/v1/warp/policies/simulate", &req)
            .await?;
        self.policy_sim = Some(res.clone());
        Ok(res)
    }

    pub async fn add_posture<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddPostureDefReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/posture", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_posture<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/posture/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn set_posture_enforcement<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        mode: String,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api
            .post_json(
                "/bff/v1/warp/posture/enforcement",
                &SetPostureEnforcementReq { mode },
            )
            .await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn recheck_posture<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: PostureRecheckReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/posture/recheck", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_tag<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddTagDefReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/tags", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_tag<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/tags/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_node_group<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddNodeGroupReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/groups", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_node_group<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/groups/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    // --- Admin / Ops ---

    pub async fn invite_user<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: InviteUserReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/users", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn set_user_role<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
        role: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/users/{}/role", encode_segment(id));
        let res: ActionResult = api.post_json(&path, &SetUserRoleReq { role }).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_user<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/users/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_role<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddRoleReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/roles", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_role<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/roles/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_api_key<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateApiKeyReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted: MintedWarpToken = api.post_json("/bff/v1/warp/api-keys", &req).await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    pub async fn revoke_api_key<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/api-keys/{}/revoke", encode_segment(id));
        let res: ActionResult = api.post_empty(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn revoke_auth_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        jti: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/auth-tokens/{}/revoke", encode_segment(jti));
        let res: ActionResult = api.post_empty(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn run_migrations<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<MigrationResult, UiError> {
        let res: MigrationResult = api.post_empty("/bff/v1/warp/ops/migrate").await?;
        self.last_migration = Some(res.clone());
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn generate_keys<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<MintedWarpToken, UiError> {
        let minted: MintedWarpToken = api.post_empty("/bff/v1/warp/ops/gen-key").await?;
        self.last_minted = Some(minted.clone());
        Ok(minted)
    }

    pub async fn verify_audit<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        org: Option<String>,
    ) -> Result<AuditVerifyResult, UiError> {
        let res: AuditVerifyResult = api
            .post_json("/bff/v1/warp/audit/verify", &VerifyAuditReq { org })
            .await?;
        self.audit_verify = Some(res.clone());
        Ok(res)
    }

    // --- Direct P2P ---

    pub async fn create_p2p<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateP2pMeshReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/p2p", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn join_p2p<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: JoinP2pMeshReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/p2p/join", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn mint_p2p_invite<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        req: MintP2pInviteReq,
    ) -> Result<MintedWarpToken, UiError> {
        let path = format!("/bff/v1/warp/p2p/{}/invite", encode_segment(name));
        let minted: MintedWarpToken = api.post_json(&path, &req).await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    pub async fn p2p_peer_action<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        action: &str,
        peer_id: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/p2p/{}/{action}", encode_segment(name));
        let res: ActionResult = api.post_json(&path, &P2pPeerActionReq { peer_id }).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_p2p_firewall<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        req: AddP2pFirewallRuleReq,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/p2p/{}/firewall", encode_segment(name));
        let res: ActionResult = api.post_json(&path, &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn remove_p2p_firewall<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        index: u32,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/p2p/{}/firewall/remove", encode_segment(name));
        let res: ActionResult = api
            .post_json(&path, &RemoveP2pFirewallRuleReq { index })
            .await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn upgrade_p2p<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        target_network_id: String,
    ) -> Result<MintedWarpToken, UiError> {
        let path = format!("/bff/v1/warp/p2p/{}/upgrade", encode_segment(name));
        let minted: MintedWarpToken = api
            .post_json(&path, &UpgradeP2pReq { target_network_id })
            .await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    pub async fn leave_p2p<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/warp/p2p/{}/leave", encode_segment(name));
        let res: ActionResult = api.post_empty(&path).await?;
        self.refresh(api).await;
        Ok(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use halo_core::MockHaloTransport;

    #[test]
    fn device_filters_cover_all_five_buckets_and_network() {
        let snap = WarpSnapshot {
            devices: vec![
                WarpDevice {
                    endpoint_id: "e1".into(),
                    name: "hive".into(),
                    network_id: Some("n1".into()),
                    agent_connected: true,
                    membership_status: Some("active".into()),
                    tags: vec!["server".into()],
                    ..Default::default()
                },
                WarpDevice {
                    endpoint_id: "e2".into(),
                    name: "pixel".into(),
                    network_id: Some("n1".into()),
                    agent_connected: false,
                    membership_status: Some("pending".into()),
                    ..Default::default()
                },
                WarpDevice {
                    endpoint_id: "e3".into(),
                    name: "old-box".into(),
                    network_id: Some("n2".into()),
                    agent_connected: false,
                    membership_status: Some("active".into()),
                    ..Default::default()
                },
                WarpDevice {
                    endpoint_id: "e4".into(),
                    name: "locked".into(),
                    network_id: Some("n2".into()),
                    agent_connected: false,
                    membership_status: Some("suspended".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut store = WarpStore {
            snapshot: LoadState::Ready(snap),
            ..Default::default()
        };
        assert_eq!(store.filtered_devices().len(), 4);

        store.device_filter = "online".into();
        assert_eq!(store.filtered_devices().len(), 1);
        assert_eq!(store.filtered_devices()[0].name, "hive");

        store.device_filter = "pending".into();
        assert_eq!(store.filtered_devices().len(), 1);
        assert_eq!(store.filtered_devices()[0].name, "pixel");

        store.device_filter = "offline".into();
        assert_eq!(store.filtered_devices().len(), 1);
        assert_eq!(store.filtered_devices()[0].name, "old-box");

        store.device_filter = "suspended".into();
        assert_eq!(store.filtered_devices().len(), 1);
        assert_eq!(store.filtered_devices()[0].name, "locked");

        store.device_filter = "all".into();
        store.device_network = "n1".into();
        assert_eq!(store.filtered_devices().len(), 2);

        store.search_query = "server".into();
        assert_eq!(store.filtered_devices().len(), 1);
    }

    #[test]
    fn refresh_preserves_ready_state_on_error() {
        fn block_on_ready<F: std::future::Future>(fut: F) -> F::Output {
            let mut fut = std::pin::pin!(fut);
            let waker = std::task::Waker::noop();
            let mut cx = std::task::Context::from_waker(waker);
            match fut.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(v) => v,
                std::task::Poll::Pending => panic!("mock future should complete immediately"),
            }
        }

        block_on_ready(async {
            let api = MockHaloTransport::new();
            let mut snap = WarpSnapshot::default();
            snap.stats.networks = 2;
            api.push_json("GET", "/bff/v1/warp/snapshot", &snap);
            api.push_err(
                "GET",
                "/bff/v1/warp/snapshot",
                UiError::upstream("transient error"),
            );

            api.push_json("GET", "/bff/v1/warp/snapshot", &snap);
            let mut store = WarpStore::default();
            store.refresh(&api).await;
            assert!(!store.refresh_failed);
            assert!(matches!(store.snapshot, LoadState::Ready(ref s) if s.stats.networks == 2));

            store.refresh(&api).await;
            assert!(matches!(store.snapshot, LoadState::Ready(ref s) if s.stats.networks == 2));
            assert!(store.refresh_failed);
            store.refresh(&api).await;
            assert!(!store.refresh_failed);
        });
    }
}

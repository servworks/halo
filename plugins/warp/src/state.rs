//! Pure Rust state store for the `warp` mesh, tunnels, SSH, posture, tokens, and audit plugin.

use crate::protocol::{
    AuditVerifyResult, KillSshReq, MintEnrollTokenReq, MintServiceTokenReq, MintedWarpToken,
    PostureRecheckReq, SshRecording, StopServeReq, StopTunnelReq, TransferActionReq, WarpDevice,
    WarpSnapshot,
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
    pub device_filter: String,
    pub search_query: String,
    pub last_minted: Option<MintedWarpToken>,
    pub audit_verify: Option<AuditVerifyResult>,
    pub active_recording: Option<SshRecording>,
}

impl WarpStore {
    pub fn filtered_devices(&self) -> Vec<&WarpDevice> {
        let Some(snap) = self.snapshot.data() else {
            return Vec::new();
        };
        let f = self.device_filter.trim().to_ascii_lowercase();
        let q = self.search_query.trim().to_ascii_lowercase();
        snap.devices
            .iter()
            .filter(|d| {
                let state_ok = match f.as_str() {
                    "" | "all" => true,
                    "online" => d.agent_connected,
                    "offline" => !d.agent_connected,
                    other => d
                        .membership_status
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(other)),
                };
                let query_ok = q.is_empty()
                    || d.name.to_ascii_lowercase().contains(&q)
                    || d.endpoint_id.to_ascii_lowercase().contains(&q)
                    || d.assigned_ip
                        .as_deref()
                        .is_some_and(|ip| ip.to_ascii_lowercase().contains(&q));
                state_ok && query_ok
            })
            .collect()
    }

    pub async fn refresh<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        self.snapshot = LoadState::Loading;
        match api.get_json::<WarpSnapshot>("/bff/v1/warp/snapshot").await {
            Ok(snap) => self.snapshot = LoadState::Ready(snap),
            Err(err) => self.snapshot = LoadState::Error(err),
        }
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

    pub async fn stop_tunnel<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: StopTunnelReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/tunnels/stop", &req).await?;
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

    pub async fn recheck_posture<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: PostureRecheckReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/warp/posture/recheck", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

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

    pub async fn mint_service_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: MintServiceTokenReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted: MintedWarpToken = api.post_json("/bff/v1/warp/service-tokens", &req).await?;
        self.last_minted = Some(minted.clone());
        Ok(minted)
    }

    pub async fn verify_audit<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<AuditVerifyResult, UiError> {
        let res: AuditVerifyResult = api.post_empty("/bff/v1/warp/audit/verify").await?;
        self.audit_verify = Some(res.clone());
        Ok(res)
    }
}

//! Browser `HaloApi` implementation over `/bff/v1/*` (`fetch` + `EventSource`).

use gloo_net::http::Request;
use halo_core::{HaloApi, HaloFuture};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, ErrorEnvelope, SessionInfo, SshKeyItem, UiError,
    bank::{
        BankOverview, CreateBankTokenReq, CreateCacheReq, CreatedBankToken, IssuedToken,
        PathListResult, PutPinReq,
    },
    cast::{
        BuilderInput, BuildersState, CastOverview, PutSecretReq, RunDetail, SecretStatus,
        SetSystemReq, TriggerRunReq,
    },
    gate::{
        AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreatePersonReq, CreatedGateToken,
        GateSnapshot, UpdatePersonReq, UpsertPolicyReq,
    },
    info::{DumpAction, DumpChangeRequest, StatusSnapshot},
    routes::{encode_repo_id, encode_segment},
    silo::{
        BatchDeleteReq, BucketConfig, CreateAccessKeyReq, CreateBucketReq, CreatedAccessKey,
        LifecyclePutReq, ObjectListResult, ObjectStat, PresignReq, S3KeySummary, ShareLink,
        SiloOverview, UpdateBucketReq,
    },
    veco::{
        AclAuditEntry, BlameLine, CreateIssueReq, CreatePatReq, CreatePatchReq, CreateReleaseReq,
        CreateRepoReq, CreatedPat, DoctorReport, GitCommitItem, GitIssue, GitPatch, GitRelease,
        GitRepoSummary, MirrorLink, RadicleRepoState, RepoBlobView, RepoSettingsView, RepoTreeView,
        SaveWikiReq, SearchHit, VecoOverview, WikiPage,
    },
    warp::{
        AuditVerifyResult, KillSshReq, MintEnrollTokenReq, MintServiceTokenReq, MintedWarpToken,
        PostureRecheckReq, SshRecording, StopServeReq, StopTunnelReq, TransferActionReq,
        WarpSnapshot,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct BrowserHaloApi {
    csrf: Rc<RefCell<String>>,
}

impl BrowserHaloApi {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_csrf(&self, token: String) {
        *self.csrf.borrow_mut() = token;
    }

    fn csrf_token(&self) -> String {
        self.csrf.borrow().clone()
    }

    async fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T, UiError> {
        let resp = Request::get(url)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|e| UiError::upstream(format!("network error: {e}")))?;
        decode_response(resp).await
    }

    async fn get_text(&self, url: &str) -> Result<String, UiError> {
        let resp = Request::get(url)
            .send()
            .await
            .map_err(|e| UiError::upstream(format!("network error: {e}")))?;
        if !resp.ok() {
            return Err(decode_error(resp).await);
        }
        resp.text()
            .await
            .map_err(|e| UiError::upstream(format!("response read error: {e}")))
    }

    async fn mutate_json<B: Serialize, T: DeserializeOwned>(
        &self,
        method: &str,
        url: &str,
        body: Option<&B>,
    ) -> Result<T, UiError> {
        let mut req = match method {
            "PUT" => Request::put(url),
            "PATCH" => Request::patch(url),
            "DELETE" => Request::delete(url),
            _ => Request::post(url),
        }
        .header("accept", "application/json")
        .header("x-halo-csrf", &self.csrf_token());

        let resp = if let Some(payload) = body {
            req = req.header("content-type", "application/json");
            req.json(payload)
                .map_err(|e| UiError::bad_request(format!("encode error: {e}")))?
                .send()
                .await
        } else {
            req.send().await
        }
        .map_err(|e| UiError::upstream(format!("network error: {e}")))?;

        decode_response(resp).await
    }
}

async fn decode_response<T: DeserializeOwned>(
    resp: gloo_net::http::Response,
) -> Result<T, UiError> {
    if !resp.ok() {
        return Err(decode_error(resp).await);
    }
    resp.json::<T>()
        .await
        .map_err(|e| UiError::upstream(format!("invalid JSON response: {e}")))
}

async fn decode_error(resp: gloo_net::http::Response) -> UiError {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if let Ok(env) = serde_json::from_str::<ErrorEnvelope>(&text) {
        return env.error;
    }
    UiError::new(
        status,
        "http_error",
        if text.trim().is_empty() {
            format!("HTTP {status}")
        } else {
            text
        },
    )
}

impl HaloApi for BrowserHaloApi {
    fn session(&self) -> HaloFuture<'_, SessionInfo> {
        Box::pin(async move {
            let info: SessionInfo = self.get_json("/bff/v1/session").await?;
            self.set_csrf(info.csrf_token.clone());
            Ok(info)
        })
    }

    fn list_ssh_keys(&self) -> HaloFuture<'_, Vec<SshKeyItem>> {
        Box::pin(async move { self.get_json("/bff/v1/ssh-keys").await })
    }

    fn add_ssh_key(&self, req: CreateSshKeyReq) -> HaloFuture<'_, SshKeyItem> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/ssh-keys", Some(&req))
                .await
        })
    }

    fn delete_ssh_key(&self, id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/ssh-keys/{}", encode_segment(&id));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn info_snapshot(&self) -> HaloFuture<'_, StatusSnapshot> {
        Box::pin(async move { self.get_json("/bff/v1/info/snapshot").await })
    }

    fn info_dump_action(
        &self,
        action: DumpAction,
        req: DumpChangeRequest,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let act = match action {
                DumpAction::Add => "add",
                DumpAction::Disk => "disk",
                DumpAction::Remove => "remove",
                DumpAction::Forget => "forget",
            };
            let url = format!("/bff/v1/info/dump/{act}");
            self.mutate_json("POST", &url, Some(&req)).await
        })
    }

    fn silo_overview(&self) -> HaloFuture<'_, SiloOverview> {
        Box::pin(async move { self.get_json("/bff/v1/silo/overview").await })
    }

    fn silo_bucket_config(&self, bucket: String) -> HaloFuture<'_, BucketConfig> {
        Box::pin(async move {
            let url = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
            self.get_json(&url).await
        })
    }

    fn silo_create_bucket(&self, req: CreateBucketReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/silo/buckets", Some(&req))
                .await
        })
    }

    fn silo_update_bucket(
        &self,
        bucket: String,
        req: UpdateBucketReq,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
            self.mutate_json("PATCH", &url, Some(&req)).await
        })
    }

    fn silo_delete_bucket(&self, bucket: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn silo_list_objects(
        &self,
        bucket: String,
        prefix: String,
        token: Option<String>,
    ) -> HaloFuture<'_, ObjectListResult> {
        Box::pin(async move {
            let mut url = format!(
                "/bff/v1/silo/buckets/{}/objects?prefix={}",
                encode_segment(&bucket),
                encode_segment(&prefix)
            );
            if let Some(t) = token {
                url.push_str("&token=");
                url.push_str(&encode_segment(&t));
            }
            self.get_json(&url).await
        })
    }

    fn silo_object_stat(&self, bucket: String, key: String) -> HaloFuture<'_, ObjectStat> {
        Box::pin(async move {
            let url = format!(
                "/bff/v1/silo/buckets/{}/object?key={}",
                encode_segment(&bucket),
                encode_segment(&key)
            );
            self.get_json(&url).await
        })
    }

    fn silo_delete_objects(
        &self,
        bucket: String,
        req: BatchDeleteReq,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!(
                "/bff/v1/silo/buckets/{}/objects/delete",
                encode_segment(&bucket)
            );
            self.mutate_json("POST", &url, Some(&req)).await
        })
    }

    fn silo_presign(&self, req: PresignReq) -> HaloFuture<'_, ShareLink> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/silo/presign", Some(&req))
                .await
        })
    }

    fn silo_put_lifecycle(
        &self,
        bucket: String,
        req: LifecyclePutReq,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/silo/buckets/{}/lifecycle", encode_segment(&bucket));
            self.mutate_json("PUT", &url, Some(&req)).await
        })
    }

    fn silo_list_keys(&self) -> HaloFuture<'_, Vec<S3KeySummary>> {
        Box::pin(async move { self.get_json("/bff/v1/silo/keys").await })
    }

    fn silo_create_key(&self, req: CreateAccessKeyReq) -> HaloFuture<'_, CreatedAccessKey> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/silo/keys", Some(&req))
                .await
        })
    }

    fn silo_revoke_key(&self, access_key_id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/silo/keys/{}", encode_segment(&access_key_id));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn bank_overview(&self) -> HaloFuture<'_, BankOverview> {
        Box::pin(async move { self.get_json("/bff/v1/bank/overview").await })
    }

    fn bank_paths(
        &self,
        cache: String,
        state: Option<String>,
        query: Option<String>,
        page: usize,
    ) -> HaloFuture<'_, PathListResult> {
        Box::pin(async move {
            let mut url = format!(
                "/bff/v1/bank/caches/{}/paths?page={page}",
                encode_segment(&cache)
            );
            if let Some(st) = state {
                url.push_str("&state=");
                url.push_str(&encode_segment(&st));
            }
            if let Some(q) = query {
                url.push_str("&q=");
                url.push_str(&encode_segment(&q));
            }
            self.get_json(&url).await
        })
    }

    fn bank_create_cache(&self, req: CreateCacheReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/bank/caches", Some(&req))
                .await
        })
    }

    fn bank_delete_cache(&self, cache: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/bank/caches/{}", encode_segment(&cache));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn bank_put_pin(&self, req: PutPinReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("PUT", "/bff/v1/bank/pins", Some(&req))
                .await
        })
    }

    fn bank_delete_pin(&self, cache: String, name: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!(
                "/bff/v1/bank/pins/{}/{}",
                encode_segment(&cache),
                encode_segment(&name)
            );
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn bank_list_tokens(&self) -> HaloFuture<'_, Vec<IssuedToken>> {
        Box::pin(async move { self.get_json("/bff/v1/bank/tokens").await })
    }

    fn bank_create_token(&self, req: CreateBankTokenReq) -> HaloFuture<'_, CreatedBankToken> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/bank/tokens", Some(&req))
                .await
        })
    }

    fn bank_revoke_token(&self, id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/bank/tokens/{}", encode_segment(&id));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn bank_trigger_gc(&self) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json::<(), _>("POST", "/bff/v1/bank/gc", None)
                .await
        })
    }

    fn cast_overview(&self) -> HaloFuture<'_, CastOverview> {
        Box::pin(async move { self.get_json("/bff/v1/cast/overview").await })
    }

    fn cast_run_detail(&self, run_id: String) -> HaloFuture<'_, RunDetail> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/runs/{}", encode_segment(&run_id));
            self.get_json(&url).await
        })
    }

    fn cast_trigger_run(&self, req: TriggerRunReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/cast/runs/trigger", Some(&req))
                .await
        })
    }

    fn cast_cancel_run(&self, run_id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/runs/{}/cancel", encode_segment(&run_id));
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn cast_restart_run(&self, run_id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/runs/{}/restart", encode_segment(&run_id));
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn cast_restart_job(&self, job_id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/jobs/{}/restart", encode_segment(&job_id));
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn cast_retry_publication(&self, pub_id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!(
                "/bff/v1/cast/publications/{}/retry",
                encode_segment(&pub_id)
            );
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn cast_job_log(&self, job_id: String) -> HaloFuture<'_, String> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/jobs/{}/log", encode_segment(&job_id));
            self.get_text(&url).await
        })
    }

    fn cast_builders(&self) -> HaloFuture<'_, BuildersState> {
        Box::pin(async move { self.get_json("/bff/v1/cast/builders").await })
    }

    fn cast_save_builder(&self, req: BuilderInput) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/cast/builders", Some(&req))
                .await
        })
    }

    fn cast_delete_builder(&self, name: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/builders/{}", encode_segment(&name));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn cast_check_builder(&self, name: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/builders/{}/check", encode_segment(&name));
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn cast_refresh_hostkey(&self, name: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/builders/{}/hostkey", encode_segment(&name));
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn cast_set_system(&self, system: String, req: SetSystemReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/cast/systems/{}", encode_segment(&system));
            self.mutate_json("PUT", &url, Some(&req)).await
        })
    }

    fn cast_list_secrets(&self, repo: Option<String>) -> HaloFuture<'_, Vec<SecretStatus>> {
        Box::pin(async move {
            let url = match repo {
                Some(r) if !r.is_empty() => {
                    format!("/bff/v1/cast/secrets?repo={}", encode_segment(&r))
                }
                _ => "/bff/v1/cast/secrets".to_owned(),
            };
            self.get_json(&url).await
        })
    }

    fn cast_put_secret(&self, req: PutSecretReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("PUT", "/bff/v1/cast/secrets", Some(&req))
                .await
        })
    }

    fn cast_delete_secret(
        &self,
        name: String,
        repo: Option<String>,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let mut url = format!("/bff/v1/cast/secrets/{}", encode_segment(&name));
            if let Some(r) = repo.filter(|s| !s.is_empty()) {
                url.push_str("?repo=");
                url.push_str(&encode_segment(&r));
            }
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn warp_snapshot(&self) -> HaloFuture<'_, WarpSnapshot> {
        Box::pin(async move { self.get_json("/bff/v1/warp/snapshot").await })
    }

    fn warp_kill_ssh(&self, req: KillSshReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/ssh/kill", Some(&req))
                .await
        })
    }

    fn warp_stop_tunnel(&self, req: StopTunnelReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/tunnels/stop", Some(&req))
                .await
        })
    }

    fn warp_stop_serve(&self, req: StopServeReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/serves/stop", Some(&req))
                .await
        })
    }

    fn warp_accept_transfer(&self, req: TransferActionReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/transfers/accept", Some(&req))
                .await
        })
    }

    fn warp_reject_transfer(&self, req: TransferActionReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/transfers/reject", Some(&req))
                .await
        })
    }

    fn warp_recheck_posture(&self, req: PostureRecheckReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/posture/recheck", Some(&req))
                .await
        })
    }

    fn warp_mint_enroll_token(&self, req: MintEnrollTokenReq) -> HaloFuture<'_, MintedWarpToken> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/enroll-tokens", Some(&req))
                .await
        })
    }

    fn warp_mint_service_token(&self, req: MintServiceTokenReq) -> HaloFuture<'_, MintedWarpToken> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/warp/service-tokens", Some(&req))
                .await
        })
    }

    fn warp_verify_audit(&self) -> HaloFuture<'_, AuditVerifyResult> {
        Box::pin(async move {
            self.mutate_json::<(), _>("POST", "/bff/v1/warp/audit/verify", None)
                .await
        })
    }

    fn warp_ssh_recording(&self, session_id: String) -> HaloFuture<'_, SshRecording> {
        Box::pin(async move {
            let url = format!("/bff/v1/warp/ssh/{}/recording", encode_segment(&session_id));
            self.get_json(&url).await
        })
    }

    fn gate_snapshot(&self) -> HaloFuture<'_, GateSnapshot> {
        Box::pin(async move { self.get_json("/bff/v1/gate/snapshot").await })
    }

    fn gate_create_person(&self, req: CreatePersonReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/gate/persons", Some(&req))
                .await
        })
    }

    fn gate_update_person(
        &self,
        name: String,
        req: UpdatePersonReq,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/gate/persons/{}", encode_segment(&name));
            self.mutate_json("PATCH", &url, Some(&req)).await
        })
    }

    fn gate_create_group(&self, req: CreateGroupReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/gate/groups", Some(&req))
                .await
        })
    }

    fn gate_create_token(&self, req: CreateGateTokenReq) -> HaloFuture<'_, CreatedGateToken> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/gate/tokens", Some(&req))
                .await
        })
    }

    fn gate_revoke_token(&self, jti: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/gate/tokens/{}", encode_segment(&jti));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn gate_revoke_all_my_tokens(&self) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json::<(), _>("POST", "/bff/v1/gate/tokens/revoke-all", None)
                .await
        })
    }

    fn gate_upsert_policy(&self, req: UpsertPolicyReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("PUT", "/bff/v1/gate/policies", Some(&req))
                .await
        })
    }

    fn gate_delete_policy(&self, group: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/gate/policies/{}", encode_segment(&group));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn gate_add_redirect_url(
        &self,
        client: String,
        req: AddRedirectUrlReq,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/gate/oauth2/{}/redirects", encode_segment(&client));
            self.mutate_json("POST", &url, Some(&req)).await
        })
    }

    fn veco_overview(&self) -> HaloFuture<'_, VecoOverview> {
        Box::pin(async move { self.get_json("/bff/v1/veco/overview").await })
    }

    fn veco_repo_summary(&self, repo: String) -> HaloFuture<'_, GitRepoSummary> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/summary", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_create_repo(&self, req: CreateRepoReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/veco/repos", Some(&req))
                .await
        })
    }

    fn veco_tree(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, RepoTreeView> {
        Box::pin(async move {
            let mut url = format!(
                "/bff/v1/veco/repo/{}/tree?path={}",
                encode_repo_id(&repo),
                encode_segment(&path)
            );
            if let Some(r) = git_ref {
                url.push_str("&ref=");
                url.push_str(&encode_segment(&r));
            }
            self.get_json(&url).await
        })
    }

    fn veco_blob(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, RepoBlobView> {
        Box::pin(async move {
            let mut url = format!(
                "/bff/v1/veco/repo/{}/blob?path={}",
                encode_repo_id(&repo),
                encode_segment(&path)
            );
            if let Some(r) = git_ref {
                url.push_str("&ref=");
                url.push_str(&encode_segment(&r));
            }
            self.get_json(&url).await
        })
    }

    fn veco_commits(
        &self,
        repo: String,
        git_ref: Option<String>,
    ) -> HaloFuture<'_, Vec<GitCommitItem>> {
        Box::pin(async move {
            let mut url = format!("/bff/v1/veco/repo/{}/commits", encode_repo_id(&repo));
            if let Some(r) = git_ref {
                url.push_str("?ref=");
                url.push_str(&encode_segment(&r));
            }
            self.get_json(&url).await
        })
    }

    fn veco_commit_detail(&self, repo: String, sha: String) -> HaloFuture<'_, GitCommitItem> {
        Box::pin(async move {
            let url = format!(
                "/bff/v1/veco/repo/{}/commit/{}",
                encode_repo_id(&repo),
                encode_segment(&sha)
            );
            self.get_json(&url).await
        })
    }

    fn veco_blame(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, Vec<BlameLine>> {
        Box::pin(async move {
            let mut url = format!(
                "/bff/v1/veco/repo/{}/blame?path={}",
                encode_repo_id(&repo),
                encode_segment(&path)
            );
            if let Some(r) = git_ref {
                url.push_str("&ref=");
                url.push_str(&encode_segment(&r));
            }
            self.get_json(&url).await
        })
    }

    fn veco_issues(&self, repo: String) -> HaloFuture<'_, Vec<GitIssue>> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/issues", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_create_issue(&self, repo: String, req: CreateIssueReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/issues", encode_repo_id(&repo));
            self.mutate_json("POST", &url, Some(&req)).await
        })
    }

    fn veco_patches(&self, repo: String) -> HaloFuture<'_, Vec<GitPatch>> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/patches", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_create_patch(&self, repo: String, req: CreatePatchReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/patches", encode_repo_id(&repo));
            self.mutate_json("POST", &url, Some(&req)).await
        })
    }

    fn veco_releases(&self, repo: String) -> HaloFuture<'_, Vec<GitRelease>> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/releases", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_create_release(
        &self,
        repo: String,
        req: CreateReleaseReq,
    ) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/releases", encode_repo_id(&repo));
            self.mutate_json("POST", &url, Some(&req)).await
        })
    }

    fn veco_wiki(&self, repo: String) -> HaloFuture<'_, Vec<WikiPage>> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/wiki", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_save_wiki(&self, repo: String, req: SaveWikiReq) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/wiki", encode_repo_id(&repo));
            self.mutate_json("POST", &url, Some(&req)).await
        })
    }

    fn veco_mirrors(&self, repo: String) -> HaloFuture<'_, Vec<MirrorLink>> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/mirrors", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_radicle(&self, repo: String) -> HaloFuture<'_, RadicleRepoState> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/radicle", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_settings(&self, repo: String) -> HaloFuture<'_, RepoSettingsView> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/repo/{}/settings", encode_repo_id(&repo));
            self.get_json(&url).await
        })
    }

    fn veco_replay_webhook(&self, repo: String, hook_id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!(
                "/bff/v1/veco/repo/{}/webhooks/{}/replay",
                encode_repo_id(&repo),
                encode_segment(&hook_id)
            );
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn veco_search(&self, query: String) -> HaloFuture<'_, Vec<SearchHit>> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/search?q={}", encode_segment(&query));
            self.get_json(&url).await
        })
    }

    fn veco_restore_trash(&self, id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/trash/{}/restore", encode_segment(&id));
            self.mutate_json::<(), _>("POST", &url, None).await
        })
    }

    fn veco_purge_trash(&self, id: String) -> HaloFuture<'_, ActionResult> {
        Box::pin(async move {
            let url = format!("/bff/v1/veco/trash/{}/purge", encode_segment(&id));
            self.mutate_json::<(), _>("DELETE", &url, None).await
        })
    }

    fn veco_acl_audit(&self) -> HaloFuture<'_, Vec<AclAuditEntry>> {
        Box::pin(async move { self.get_json("/bff/v1/veco/acl/audit").await })
    }

    fn veco_doctor(&self) -> HaloFuture<'_, DoctorReport> {
        Box::pin(async move { self.get_json("/bff/v1/veco/doctor").await })
    }

    fn veco_create_pat(&self, req: CreatePatReq) -> HaloFuture<'_, CreatedPat> {
        Box::pin(async move {
            self.mutate_json("POST", "/bff/v1/veco/tokens", Some(&req))
                .await
        })
    }
}

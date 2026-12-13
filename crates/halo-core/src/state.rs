//! Pure Rust per-app state stores and reducers shared between `halo-web` and future `halo-morf`.

use crate::api::HaloApi;
use crate::format::{
    strip_ansi, validate_bucket, validate_cache_name, validate_host, validate_keep,
    validate_namespace_path, validate_pin_name, validate_repository, validate_s3_key,
    validate_s3_prefix, validate_segment, validate_slug, validate_store_path, validate_target_name,
    validate_user,
};
use halo_protocol::{
    ActionResult, Flash, UiError,
    bank::{
        BankOverview, CreateBankTokenReq, CreateCacheReq, CreatedBankToken, IssuedToken,
        PathListResult, PutPinReq,
    },
    cast::{
        BuilderInput, BuildersState, CastOverview, LogStreamEvent, PutSecretReq, RunDetail,
        RunSummary, SecretStatus, SetSystemReq, TriggerRunReq,
    },
    gate::{
        AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreatePersonReq, CreatedGateToken,
        GateSnapshot, IdGroup, UpdatePersonReq, UpsertPolicyReq,
    },
    info::{DumpAction, DumpChangeRequest, StatusProblem, StatusSnapshot, ViewLayout},
    silo::{
        BatchDeleteReq, BucketConfig, BucketSummary, CreateAccessKeyReq, CreateBucketReq,
        CreatedAccessKey, LifecyclePutReq, ObjectListResult, ObjectStat, PresignReq, S3KeySummary,
        ShareLink, SiloOverview, UpdateBucketReq,
    },
    veco::{
        AclAuditEntry, BlameLine, CreateIssueReq, CreatePatReq, CreatePatchReq, CreateReleaseReq,
        CreateRepoReq, CreatedPat, DoctorReport, GitCommitItem, GitIssue, GitPatch, GitRelease,
        GitRepoSummary, MirrorLink, RadicleRepoState, RepoBlobView, RepoSettingsView, RepoTab,
        RepoTreeView, SaveWikiReq, SearchHit, VecoOverview, WikiPage,
    },
    warp::{
        AuditVerifyResult, KillSshReq, MintEnrollTokenReq, MintServiceTokenReq, MintedWarpToken,
        PostureRecheckReq, SshRecording, StopServeReq, StopTunnelReq, TransferActionReq,
        WarpDevice, WarpSnapshot,
    },
};
use std::collections::BTreeSet;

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

/// Pure Rust store for the `info` status & dump-target dashboard.
#[derive(Debug, Clone, Default)]
pub struct InfoStore {
    pub snapshot: LoadState<StatusSnapshot>,
    pub layout: ViewLayout,
    pub selected_section: String,
    pub selected_tab: String,
    pub problem_host_filter: Option<String>,
    pub problem_topic_filter: Option<String>,
    pub last_flash: Option<Flash>,
}

impl InfoStore {
    pub fn new() -> Self {
        Self {
            snapshot: LoadState::Idle,
            layout: ViewLayout::Machine,
            selected_section: "hive".to_owned(),
            selected_tab: "overview".to_owned(),
            problem_host_filter: None,
            problem_topic_filter: None,
            last_flash: None,
        }
    }

    pub fn toggle_layout(&mut self) {
        self.layout = match self.layout {
            ViewLayout::Machine => {
                self.selected_section = "servers".to_owned();
                self.selected_tab = "overview".to_owned();
                ViewLayout::Function
            }
            ViewLayout::Function => {
                self.selected_section = "hive".to_owned();
                self.selected_tab = "overview".to_owned();
                ViewLayout::Machine
            }
        };
    }

    pub fn filtered_problems(&self) -> Vec<&StatusProblem> {
        let Some(snap) = self.snapshot.data() else {
            return Vec::new();
        };
        snap.problems
            .iter()
            .filter(|p| {
                self.problem_host_filter
                    .as_deref()
                    .is_none_or(|h| p.host == h)
                    && self
                        .problem_topic_filter
                        .as_deref()
                        .is_none_or(|t| p.topic == t)
            })
            .collect()
    }

    pub fn validate_dump_request(
        action: &DumpAction,
        req: &DumpChangeRequest,
    ) -> Result<(), UiError> {
        if !validate_target_name(req.name.trim()) {
            return Err(UiError::bad_request(
                "target name must be 1..31 lowercase alphanumeric or dash characters",
            ));
        }
        if matches!(action, DumpAction::Add) {
            let keep = req.keep.as_deref().unwrap_or("14d 8w 12m").trim();
            if !validate_keep(keep) {
                return Err(UiError::bad_request(
                    "keep schedule must look like `14d 8w 12m`",
                ));
            }
            if req.kind.as_deref() == Some("restic") {
                let repo = req.repository.as_deref().unwrap_or("").trim();
                if !validate_repository(repo) {
                    return Err(UiError::bad_request(
                        "restic repository must be rclone:<remote>:<path> or s3:https://<host>/<path>",
                    ));
                }
            } else {
                let host = req.host.as_deref().unwrap_or("").trim();
                let user = req.user.as_deref().unwrap_or("dump").trim();
                if !validate_host(host) || !validate_user(user) {
                    return Err(UiError::bad_request("invalid btrbk host or user"));
                }
            }
        }
        Ok(())
    }

    pub async fn refresh(&mut self, api: &dyn HaloApi) {
        self.snapshot = LoadState::Loading;
        match api.info_snapshot().await {
            Ok(snap) => self.snapshot = LoadState::Ready(snap),
            Err(err) => self.snapshot = LoadState::Error(err),
        }
    }

    pub async fn submit_dump(
        &mut self,
        api: &dyn HaloApi,
        action: DumpAction,
        req: DumpChangeRequest,
    ) -> Result<ActionResult, UiError> {
        Self::validate_dump_request(&action, &req)?;
        let res = api.info_dump_action(action, req).await?;
        self.last_flash = Some(if res.ok {
            Flash::success(&res.message)
        } else {
            Flash::error(&res.message)
        });
        self.refresh(api).await;
        Ok(res)
    }
}

/// Pure Rust store for the `silo` S3 object storage app.
#[derive(Debug, Clone, Default)]
pub struct SiloStore {
    pub overview: LoadState<SiloOverview>,
    pub bucket_filter: String,
    pub active_bucket: Option<String>,
    pub active_prefix: String,
    pub bucket_config: LoadState<BucketConfig>,
    pub objects: LoadState<ObjectListResult>,
    pub selected_keys: BTreeSet<String>,
    pub object_stat: Option<ObjectStat>,
    pub share_link: Option<ShareLink>,
    pub keys: LoadState<Vec<S3KeySummary>>,
    pub last_created_key: Option<CreatedAccessKey>,
    pub show_revoked_keys: bool,
}

impl SiloStore {
    pub fn filtered_buckets(&self) -> Vec<&BucketSummary> {
        let Some(ov) = self.overview.data() else {
            return Vec::new();
        };
        let q = self.bucket_filter.trim().to_ascii_lowercase();
        ov.buckets
            .iter()
            .filter(|b| q.is_empty() || b.name.to_ascii_lowercase().contains(&q))
            .collect()
    }

    pub fn visible_keys(&self) -> Vec<&S3KeySummary> {
        let Some(list) = self.keys.data() else {
            return Vec::new();
        };
        list.iter()
            .filter(|k| self.show_revoked_keys || !k.revoked)
            .collect()
    }

    pub async fn load_overview(&mut self, api: &dyn HaloApi) {
        self.overview = LoadState::Loading;
        match api.silo_overview().await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    pub async fn open_bucket(&mut self, api: &dyn HaloApi, bucket: String, prefix: String) {
        if !validate_bucket(&bucket) || !validate_s3_prefix(&prefix) {
            self.objects = LoadState::Error(UiError::bad_request("invalid bucket or prefix"));
            return;
        }
        self.active_bucket = Some(bucket.clone());
        self.active_prefix = prefix.clone();
        self.selected_keys.clear();
        self.objects = LoadState::Loading;
        self.bucket_config = LoadState::Loading;
        match api.silo_list_objects(bucket.clone(), prefix, None).await {
            Ok(list) => self.objects = LoadState::Ready(list),
            Err(err) => self.objects = LoadState::Error(err),
        }
        match api.silo_bucket_config(bucket).await {
            Ok(cfg) => self.bucket_config = LoadState::Ready(cfg),
            Err(err) => self.bucket_config = LoadState::Error(err),
        }
    }

    pub async fn create_bucket(
        &mut self,
        api: &dyn HaloApi,
        req: CreateBucketReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&req.name) {
            return Err(UiError::bad_request("invalid S3 bucket name"));
        }
        let res = api.silo_create_bucket(req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn update_bucket(
        &mut self,
        api: &dyn HaloApi,
        bucket: String,
        req: UpdateBucketReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let res = api.silo_update_bucket(bucket.clone(), req).await?;
        self.open_bucket(api, bucket, self.active_prefix.clone())
            .await;
        Ok(res)
    }

    pub async fn presign(
        &mut self,
        api: &dyn HaloApi,
        req: PresignReq,
    ) -> Result<ShareLink, UiError> {
        if !validate_bucket(&req.bucket) || !validate_s3_key(&req.key) {
            return Err(UiError::bad_request("invalid bucket or object key"));
        }
        if req.ttl_seconds == 0 || req.ttl_seconds > 7 * 86400 {
            return Err(UiError::bad_request("share TTL must be between 1s and 7d"));
        }
        let link = api.silo_presign(req).await?;
        self.share_link = Some(link.clone());
        Ok(link)
    }

    pub async fn delete_selected(&mut self, api: &dyn HaloApi) -> Result<ActionResult, UiError> {
        let Some(bucket) = self.active_bucket.clone() else {
            return Err(UiError::bad_request("no bucket selected"));
        };
        let keys: Vec<String> = self.selected_keys.iter().cloned().collect();
        if keys.is_empty() {
            return Err(UiError::bad_request("no objects selected"));
        }
        let res = api
            .silo_delete_objects(bucket.clone(), BatchDeleteReq { keys })
            .await?;
        self.selected_keys.clear();
        self.open_bucket(api, bucket, self.active_prefix.clone())
            .await;
        Ok(res)
    }

    pub async fn save_lifecycle(
        &mut self,
        api: &dyn HaloApi,
        bucket: String,
        req: LifecyclePutReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.silo_put_lifecycle(bucket.clone(), req).await?;
        self.open_bucket(api, bucket, self.active_prefix.clone())
            .await;
        Ok(res)
    }

    pub async fn load_keys(&mut self, api: &dyn HaloApi) {
        self.keys = LoadState::Loading;
        match api.silo_list_keys().await {
            Ok(list) => self.keys = LoadState::Ready(list),
            Err(err) => self.keys = LoadState::Error(err),
        }
    }

    pub async fn create_key(
        &mut self,
        api: &dyn HaloApi,
        req: CreateAccessKeyReq,
    ) -> Result<CreatedAccessKey, UiError> {
        if req.name.trim().is_empty() {
            return Err(UiError::bad_request("key name is required"));
        }
        let created = api.silo_create_key(req).await?;
        self.last_created_key = Some(created.clone());
        self.load_keys(api).await;
        Ok(created)
    }
}

/// Pure Rust store for the `bank` binary cache, pins, tokens, and artifacts app.
#[derive(Debug, Clone, Default)]
pub struct BankStore {
    pub overview: LoadState<BankOverview>,
    pub active_cache: Option<String>,
    pub path_state_filter: Option<String>,
    pub path_query: String,
    pub path_page: usize,
    pub paths: LoadState<PathListResult>,
    pub tokens: LoadState<Vec<IssuedToken>>,
    pub last_created_token: Option<CreatedBankToken>,
}

impl BankStore {
    pub async fn load_overview(&mut self, api: &dyn HaloApi) {
        self.overview = LoadState::Loading;
        match api.bank_overview().await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    pub async fn load_paths(&mut self, api: &dyn HaloApi, cache: String, page: usize) {
        if !validate_cache_name(&cache) {
            self.paths = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.active_cache = Some(cache.clone());
        self.path_page = page.max(1);
        self.paths = LoadState::Loading;
        let query = if self.path_query.trim().is_empty() {
            None
        } else {
            Some(self.path_query.trim().to_owned())
        };
        match api
            .bank_paths(cache, self.path_state_filter.clone(), query, self.path_page)
            .await
        {
            Ok(res) => self.paths = LoadState::Ready(res),
            Err(err) => self.paths = LoadState::Error(err),
        }
    }

    pub async fn create_cache(
        &mut self,
        api: &dyn HaloApi,
        req: CreateCacheReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&req.name) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let res = api.bank_create_cache(req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn put_pin(
        &mut self,
        api: &dyn HaloApi,
        req: PutPinReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&req.cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        if !validate_pin_name(&req.name) {
            return Err(UiError::bad_request("invalid pin name"));
        }
        if !validate_store_path(&req.store_path) {
            return Err(UiError::bad_request(
                "store path must be a valid /nix/store/... path",
            ));
        }
        let res = api.bank_put_pin(req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn load_tokens(&mut self, api: &dyn HaloApi) {
        self.tokens = LoadState::Loading;
        match api.bank_list_tokens().await {
            Ok(list) => self.tokens = LoadState::Ready(list),
            Err(err) => self.tokens = LoadState::Error(err),
        }
    }

    pub async fn create_token(
        &mut self,
        api: &dyn HaloApi,
        req: CreateBankTokenReq,
    ) -> Result<CreatedBankToken, UiError> {
        if !validate_cache_name(&req.cache) || !validate_slug(&req.sub) {
            return Err(UiError::bad_request("invalid cache or subject"));
        }
        let created = api.bank_create_token(req).await?;
        self.last_created_token = Some(created.clone());
        self.load_tokens(api).await;
        Ok(created)
    }
}

/// Pure Rust store for the `cast` CI builds, live logs, builders, and secrets app.
#[derive(Debug, Clone, Default)]
pub struct CastStore {
    pub overview: LoadState<CastOverview>,
    pub status_filter: String,
    pub repo_filter: String,
    pub active_run: LoadState<RunDetail>,
    pub active_log_job: Option<String>,
    pub log_buffer: String,
    pub log_truncated: bool,
    pub log_streaming: bool,
    pub builders: LoadState<BuildersState>,
    pub secrets: LoadState<Vec<SecretStatus>>,
}

impl CastStore {
    pub fn filtered_runs(&self) -> Vec<&RunSummary> {
        let Some(ov) = self.overview.data() else {
            return Vec::new();
        };
        let sf = self.status_filter.trim().to_ascii_lowercase();
        let rf = self.repo_filter.trim().to_ascii_lowercase();
        ov.runs
            .iter()
            .filter(|r| {
                (sf.is_empty() || sf == "all" || r.status.eq_ignore_ascii_case(&sf))
                    && (rf.is_empty() || r.repo.to_ascii_lowercase().contains(&rf))
            })
            .collect()
    }

    pub fn apply_log_event(&mut self, ev: LogStreamEvent) {
        match ev {
            LogStreamEvent::Reset { truncated, .. } => {
                self.log_buffer.clear();
                self.log_truncated = truncated;
                self.log_streaming = true;
            }
            LogStreamEvent::Data { chunk } => {
                self.log_buffer.push_str(&strip_ansi(&chunk));
            }
            LogStreamEvent::Done => {
                self.log_streaming = false;
            }
            LogStreamEvent::Error { error } => {
                self.log_streaming = false;
                self.log_buffer
                    .push_str(&format!("\n[stream error] {error}\n"));
            }
        }
    }

    pub async fn load_overview(&mut self, api: &dyn HaloApi) {
        self.overview = LoadState::Loading;
        match api.cast_overview().await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    pub async fn load_run(&mut self, api: &dyn HaloApi, run_id: String) {
        self.active_run = LoadState::Loading;
        match api.cast_run_detail(run_id).await {
            Ok(d) => self.active_run = LoadState::Ready(d),
            Err(err) => self.active_run = LoadState::Error(err),
        }
    }

    pub async fn trigger_run(
        &mut self,
        api: &dyn HaloApi,
        req: TriggerRunReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_namespace_path(&req.repo) {
            return Err(UiError::bad_request("invalid repository path"));
        }
        let res = api.cast_trigger_run(req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn load_builders(&mut self, api: &dyn HaloApi) {
        self.builders = LoadState::Loading;
        match api.cast_builders().await {
            Ok(b) => self.builders = LoadState::Ready(b),
            Err(err) => self.builders = LoadState::Error(err),
        }
    }

    pub async fn save_builder(
        &mut self,
        api: &dyn HaloApi,
        req: BuilderInput,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) || req.address.trim().is_empty() {
            return Err(UiError::bad_request("invalid builder name or address"));
        }
        let res = api.cast_save_builder(req).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn set_system(
        &mut self,
        api: &dyn HaloApi,
        system: String,
        req: SetSystemReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.cast_set_system(system, req).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn load_secrets(&mut self, api: &dyn HaloApi, repo: Option<String>) {
        self.secrets = LoadState::Loading;
        match api.cast_list_secrets(repo).await {
            Ok(s) => self.secrets = LoadState::Ready(s),
            Err(err) => self.secrets = LoadState::Error(err),
        }
    }

    pub async fn put_secret(
        &mut self,
        api: &dyn HaloApi,
        req: PutSecretReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) || req.value.is_empty() {
            return Err(UiError::bad_request("secret name and value are required"));
        }
        let repo = req.repo.clone();
        let res = api.cast_put_secret(req).await?;
        self.load_secrets(api, repo).await;
        Ok(res)
    }
}

/// Pure Rust store for the `warp` mesh, tunnels, SSH, posture, tokens, and audit app.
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

    pub async fn refresh(&mut self, api: &dyn HaloApi) {
        self.snapshot = LoadState::Loading;
        match api.warp_snapshot().await {
            Ok(snap) => self.snapshot = LoadState::Ready(snap),
            Err(err) => self.snapshot = LoadState::Error(err),
        }
    }

    pub async fn kill_ssh(
        &mut self,
        api: &dyn HaloApi,
        req: KillSshReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.warp_kill_ssh(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn stop_tunnel(
        &mut self,
        api: &dyn HaloApi,
        req: StopTunnelReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.warp_stop_tunnel(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn stop_serve(
        &mut self,
        api: &dyn HaloApi,
        req: StopServeReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.warp_stop_serve(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn accept_transfer(
        &mut self,
        api: &dyn HaloApi,
        req: TransferActionReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.warp_accept_transfer(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn reject_transfer(
        &mut self,
        api: &dyn HaloApi,
        req: TransferActionReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.warp_reject_transfer(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn recheck_posture(
        &mut self,
        api: &dyn HaloApi,
        req: PostureRecheckReq,
    ) -> Result<ActionResult, UiError> {
        let res = api.warp_recheck_posture(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn mint_enroll_token(
        &mut self,
        api: &dyn HaloApi,
        req: MintEnrollTokenReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted = api.warp_mint_enroll_token(req).await?;
        self.last_minted = Some(minted.clone());
        self.refresh(api).await;
        Ok(minted)
    }

    pub async fn mint_service_token(
        &mut self,
        api: &dyn HaloApi,
        req: MintServiceTokenReq,
    ) -> Result<MintedWarpToken, UiError> {
        let minted = api.warp_mint_service_token(req).await?;
        self.last_minted = Some(minted.clone());
        Ok(minted)
    }

    pub async fn verify_audit(&mut self, api: &dyn HaloApi) -> Result<AuditVerifyResult, UiError> {
        let res = api.warp_verify_audit().await?;
        self.audit_verify = Some(res.clone());
        Ok(res)
    }
}

/// Pure Rust store for the `gate` identity, PQ tokens, revocations & policies app.
#[derive(Debug, Clone, Default)]
pub struct GateStore {
    pub snapshot: LoadState<GateSnapshot>,
    pub group_category_filter: String,
    pub search_query: String,
    pub last_created_token: Option<CreatedGateToken>,
}

impl GateStore {
    pub fn group_category(name: &str) -> &'static str {
        if name.starts_with("idm_") || name.starts_with("system_") {
            "system"
        } else if name.ends_with("_users") || name.ends_with("_admins") {
            "site"
        } else {
            "custom"
        }
    }

    pub fn filtered_groups(&self) -> Vec<&IdGroup> {
        let Some(snap) = self.snapshot.data() else {
            return Vec::new();
        };
        let cat = self.group_category_filter.trim().to_ascii_lowercase();
        let q = self.search_query.trim().to_ascii_lowercase();
        snap.groups
            .iter()
            .filter(|g| {
                (cat.is_empty() || cat == "all" || Self::group_category(&g.name) == cat)
                    && (q.is_empty() || g.name.to_ascii_lowercase().contains(&q))
            })
            .collect()
    }

    pub async fn refresh(&mut self, api: &dyn HaloApi) {
        self.snapshot = LoadState::Loading;
        match api.gate_snapshot().await {
            Ok(snap) => self.snapshot = LoadState::Ready(snap),
            Err(err) => self.snapshot = LoadState::Error(err),
        }
    }

    pub async fn create_person(
        &mut self,
        api: &dyn HaloApi,
        req: CreatePersonReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) || req.display_name.trim().is_empty() {
            return Err(UiError::bad_request("invalid username or display name"));
        }
        let res = api.gate_create_person(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn update_person(
        &mut self,
        api: &dyn HaloApi,
        name: String,
        mut req: UpdatePersonReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&name) {
            return Err(UiError::bad_request("invalid person slug"));
        }
        // Normalize blank legal_name to None so Kanidm never rejects empty attributes.
        if req
            .legal_name
            .as_deref()
            .is_some_and(|v| v.trim().is_empty())
        {
            req.legal_name = None;
        }
        let res = api.gate_update_person(name, req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_group(
        &mut self,
        api: &dyn HaloApi,
        req: CreateGroupReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) {
            return Err(UiError::bad_request("invalid group name"));
        }
        let res = api.gate_create_group(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_token(
        &mut self,
        api: &dyn HaloApi,
        req: CreateGateTokenReq,
    ) -> Result<CreatedGateToken, UiError> {
        if !validate_slug(&req.sub) {
            return Err(UiError::bad_request("invalid token subject"));
        }
        let created = api.gate_create_token(req).await?;
        self.last_created_token = Some(created.clone());
        self.refresh(api).await;
        Ok(created)
    }

    pub async fn upsert_policy(
        &mut self,
        api: &dyn HaloApi,
        req: UpsertPolicyReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.group) {
            return Err(UiError::bad_request("invalid group name"));
        }
        let res = api.gate_upsert_policy(req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_redirect_url(
        &mut self,
        api: &dyn HaloApi,
        client: String,
        req: AddRedirectUrlReq,
    ) -> Result<ActionResult, UiError> {
        if !req.url.starts_with("https://") && !req.url.starts_with("http://127.0.0.1") {
            return Err(UiError::bad_request(
                "redirect URL must use https:// or loopback http",
            ));
        }
        let res = api.gate_add_redirect_url(client, req).await?;
        self.refresh(api).await;
        Ok(res)
    }
}

/// Pure Rust store for the `veco` forge app with strict lazy per-tab hydration.
#[derive(Debug, Clone, Default)]
pub struct VecoStore {
    pub overview: LoadState<VecoOverview>,
    pub repo_filter: String,
    pub active_repo: Option<GitRepoSummary>,
    pub active_ref: Option<String>,
    pub active_tab: RepoTab,
    pub tree: LoadState<RepoTreeView>,
    pub blob: Option<RepoBlobView>,
    pub commits: LoadState<Vec<GitCommitItem>>,
    pub active_commit: Option<GitCommitItem>,
    pub blame: Option<Vec<BlameLine>>,
    pub issues: LoadState<Vec<GitIssue>>,
    pub patches: LoadState<Vec<GitPatch>>,
    pub releases: LoadState<Vec<GitRelease>>,
    pub wiki: LoadState<Vec<WikiPage>>,
    pub mirrors: LoadState<Vec<MirrorLink>>,
    pub radicle: LoadState<RadicleRepoState>,
    pub settings: LoadState<RepoSettingsView>,
    pub search_hits: LoadState<Vec<SearchHit>>,
    pub acl_audit: LoadState<Vec<AclAuditEntry>>,
    pub doctor: LoadState<DoctorReport>,
    pub last_pat: Option<CreatedPat>,
}

impl VecoStore {
    pub fn filtered_repos(&self) -> Vec<&GitRepoSummary> {
        let Some(ov) = self.overview.data() else {
            return Vec::new();
        };
        let q = self.repo_filter.trim().to_ascii_lowercase();
        ov.repos
            .iter()
            .filter(|r| {
                q.is_empty()
                    || r.full_name.to_ascii_lowercase().contains(&q)
                    || r.description.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    pub async fn load_overview(&mut self, api: &dyn HaloApi) {
        self.overview = LoadState::Loading;
        match api.veco_overview().await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    /// Opens a repository by loading only its summary and the requested tab.
    pub async fn open_repo(&mut self, api: &dyn HaloApi, full_name: String, tab: RepoTab) {
        if !validate_namespace_path(&full_name) {
            self.tree = LoadState::Error(UiError::bad_request("invalid repository path"));
            return;
        }
        self.active_tab = tab;
        self.blob = None;
        self.blame = None;
        self.active_commit = None;
        match api.veco_repo_summary(full_name.clone()).await {
            Ok(summary) => {
                self.active_ref = Some(summary.default_branch.clone());
                self.active_repo = Some(summary);
                self.load_active_tab(api).await;
            }
            Err(err) => self.tree = LoadState::Error(err),
        }
    }

    pub async fn load_active_tab(&mut self, api: &dyn HaloApi) {
        let Some(repo) = self.active_repo.as_ref().map(|r| r.full_name.clone()) else {
            return;
        };
        let git_ref = self.active_ref.clone();
        match self.active_tab {
            RepoTab::Code => {
                self.tree = LoadState::Loading;
                match api.veco_tree(repo, git_ref, String::new()).await {
                    Ok(t) => self.tree = LoadState::Ready(t),
                    Err(e) => self.tree = LoadState::Error(e),
                }
            }
            RepoTab::Commits => {
                self.commits = LoadState::Loading;
                match api.veco_commits(repo, git_ref).await {
                    Ok(c) => self.commits = LoadState::Ready(c),
                    Err(e) => self.commits = LoadState::Error(e),
                }
            }
            RepoTab::Issues => {
                self.issues = LoadState::Loading;
                match api.veco_issues(repo).await {
                    Ok(i) => self.issues = LoadState::Ready(i),
                    Err(e) => self.issues = LoadState::Error(e),
                }
            }
            RepoTab::Patches => {
                self.patches = LoadState::Loading;
                match api.veco_patches(repo).await {
                    Ok(p) => self.patches = LoadState::Ready(p),
                    Err(e) => self.patches = LoadState::Error(e),
                }
            }
            RepoTab::Releases => {
                self.releases = LoadState::Loading;
                match api.veco_releases(repo).await {
                    Ok(r) => self.releases = LoadState::Ready(r),
                    Err(e) => self.releases = LoadState::Error(e),
                }
            }
            RepoTab::Wiki => {
                self.wiki = LoadState::Loading;
                match api.veco_wiki(repo).await {
                    Ok(w) => self.wiki = LoadState::Ready(w),
                    Err(e) => self.wiki = LoadState::Error(e),
                }
            }
            RepoTab::Mirrors => {
                self.mirrors = LoadState::Loading;
                match api.veco_mirrors(repo).await {
                    Ok(m) => self.mirrors = LoadState::Ready(m),
                    Err(e) => self.mirrors = LoadState::Error(e),
                }
            }
            RepoTab::Radicle => {
                self.radicle = LoadState::Loading;
                match api.veco_radicle(repo).await {
                    Ok(r) => self.radicle = LoadState::Ready(r),
                    Err(e) => self.radicle = LoadState::Error(e),
                }
            }
            RepoTab::Settings => {
                self.settings = LoadState::Loading;
                match api.veco_settings(repo).await {
                    Ok(s) => self.settings = LoadState::Ready(s),
                    Err(e) => self.settings = LoadState::Error(e),
                }
            }
        }
    }

    pub async fn create_repo(
        &mut self,
        api: &dyn HaloApi,
        req: CreateRepoReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_namespace_path(&req.owner) || !validate_segment(&req.name) {
            return Err(UiError::bad_request("invalid repository owner or name"));
        }
        let res = api.veco_create_repo(req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn create_issue(
        &mut self,
        api: &dyn HaloApi,
        repo: String,
        req: CreateIssueReq,
    ) -> Result<ActionResult, UiError> {
        if req.title.trim().is_empty() {
            return Err(UiError::bad_request("issue title is required"));
        }
        let res = api.veco_create_issue(repo, req).await?;
        self.active_tab = RepoTab::Issues;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn create_patch(
        &mut self,
        api: &dyn HaloApi,
        repo: String,
        req: CreatePatchReq,
    ) -> Result<ActionResult, UiError> {
        if req.title.trim().is_empty() || req.head_branch.trim().is_empty() {
            return Err(UiError::bad_request(
                "patch title and head branch are required",
            ));
        }
        let res = api.veco_create_patch(repo, req).await?;
        self.active_tab = RepoTab::Patches;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn create_release(
        &mut self,
        api: &dyn HaloApi,
        repo: String,
        req: CreateReleaseReq,
    ) -> Result<ActionResult, UiError> {
        if req.tag_name.trim().is_empty() || req.title.trim().is_empty() {
            return Err(UiError::bad_request(
                "tag name and release title are required",
            ));
        }
        let res = api.veco_create_release(repo, req).await?;
        self.active_tab = RepoTab::Releases;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn save_wiki(
        &mut self,
        api: &dyn HaloApi,
        repo: String,
        req: SaveWikiReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.slug) || req.title.trim().is_empty() {
            return Err(UiError::bad_request("invalid wiki slug or title"));
        }
        let res = api.veco_save_wiki(repo, req).await?;
        self.active_tab = RepoTab::Wiki;
        self.load_active_tab(api).await;
        Ok(res)
    }

    pub async fn create_pat(
        &mut self,
        api: &dyn HaloApi,
        mut req: CreatePatReq,
    ) -> Result<CreatedPat, UiError> {
        if req.name.trim().is_empty() {
            return Err(UiError::bad_request("token name is required"));
        }
        // Safe least-privilege default scopes (never wildcard/admin by default).
        if req.scopes.is_empty() {
            req.scopes = vec!["repo:read".to_owned()];
        }
        let pat = api.veco_create_pat(req).await?;
        self.last_pat = Some(pat.clone());
        Ok(pat)
    }
}

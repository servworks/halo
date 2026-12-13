//! Renderer-agnostic `HaloApi` async trait and deterministic `MockHaloApi`.

use futures_core::Future;
use halo_protocol::{
    ActionResult, AppKind, CreateSshKeyReq, Identity, ReadyzInfo, SessionInfo, SshKeyItem, UiError,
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
use std::pin::Pin;
use std::sync::{Arc, Mutex};

pub type HaloFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, UiError>> + 'a>>;

/// Transport-agnostic BFF API implemented by `BrowserHaloApi` (WASM) and future `NativeHttpHaloApi`.
pub trait HaloApi {
    fn session(&self) -> HaloFuture<'_, SessionInfo>;
    fn list_ssh_keys(&self) -> HaloFuture<'_, Vec<SshKeyItem>>;
    fn add_ssh_key(&self, req: CreateSshKeyReq) -> HaloFuture<'_, SshKeyItem>;
    fn delete_ssh_key(&self, id: String) -> HaloFuture<'_, ActionResult>;

    // info
    fn info_snapshot(&self) -> HaloFuture<'_, StatusSnapshot>;
    fn info_dump_action(
        &self,
        action: DumpAction,
        req: DumpChangeRequest,
    ) -> HaloFuture<'_, ActionResult>;

    // silo
    fn silo_overview(&self) -> HaloFuture<'_, SiloOverview>;
    fn silo_bucket_config(&self, bucket: String) -> HaloFuture<'_, BucketConfig>;
    fn silo_create_bucket(&self, req: CreateBucketReq) -> HaloFuture<'_, ActionResult>;
    fn silo_update_bucket(
        &self,
        bucket: String,
        req: UpdateBucketReq,
    ) -> HaloFuture<'_, ActionResult>;
    fn silo_delete_bucket(&self, bucket: String) -> HaloFuture<'_, ActionResult>;
    fn silo_list_objects(
        &self,
        bucket: String,
        prefix: String,
        token: Option<String>,
    ) -> HaloFuture<'_, ObjectListResult>;
    fn silo_object_stat(&self, bucket: String, key: String) -> HaloFuture<'_, ObjectStat>;
    fn silo_delete_objects(
        &self,
        bucket: String,
        req: BatchDeleteReq,
    ) -> HaloFuture<'_, ActionResult>;
    fn silo_presign(&self, req: PresignReq) -> HaloFuture<'_, ShareLink>;
    fn silo_put_lifecycle(
        &self,
        bucket: String,
        req: LifecyclePutReq,
    ) -> HaloFuture<'_, ActionResult>;
    fn silo_list_keys(&self) -> HaloFuture<'_, Vec<S3KeySummary>>;
    fn silo_create_key(&self, req: CreateAccessKeyReq) -> HaloFuture<'_, CreatedAccessKey>;
    fn silo_revoke_key(&self, access_key_id: String) -> HaloFuture<'_, ActionResult>;

    // bank
    fn bank_overview(&self) -> HaloFuture<'_, BankOverview>;
    fn bank_paths(
        &self,
        cache: String,
        state: Option<String>,
        query: Option<String>,
        page: usize,
    ) -> HaloFuture<'_, PathListResult>;
    fn bank_create_cache(&self, req: CreateCacheReq) -> HaloFuture<'_, ActionResult>;
    fn bank_delete_cache(&self, cache: String) -> HaloFuture<'_, ActionResult>;
    fn bank_put_pin(&self, req: PutPinReq) -> HaloFuture<'_, ActionResult>;
    fn bank_delete_pin(&self, cache: String, name: String) -> HaloFuture<'_, ActionResult>;
    fn bank_list_tokens(&self) -> HaloFuture<'_, Vec<IssuedToken>>;
    fn bank_create_token(&self, req: CreateBankTokenReq) -> HaloFuture<'_, CreatedBankToken>;
    fn bank_revoke_token(&self, id: String) -> HaloFuture<'_, ActionResult>;
    fn bank_trigger_gc(&self) -> HaloFuture<'_, ActionResult>;

    // cast
    fn cast_overview(&self) -> HaloFuture<'_, CastOverview>;
    fn cast_run_detail(&self, run_id: String) -> HaloFuture<'_, RunDetail>;
    fn cast_trigger_run(&self, req: TriggerRunReq) -> HaloFuture<'_, ActionResult>;
    fn cast_cancel_run(&self, run_id: String) -> HaloFuture<'_, ActionResult>;
    fn cast_restart_run(&self, run_id: String) -> HaloFuture<'_, ActionResult>;
    fn cast_restart_job(&self, job_id: String) -> HaloFuture<'_, ActionResult>;
    fn cast_retry_publication(&self, pub_id: String) -> HaloFuture<'_, ActionResult>;
    fn cast_job_log(&self, job_id: String) -> HaloFuture<'_, String>;
    fn cast_builders(&self) -> HaloFuture<'_, BuildersState>;
    fn cast_save_builder(&self, req: BuilderInput) -> HaloFuture<'_, ActionResult>;
    fn cast_delete_builder(&self, name: String) -> HaloFuture<'_, ActionResult>;
    fn cast_check_builder(&self, name: String) -> HaloFuture<'_, ActionResult>;
    fn cast_refresh_hostkey(&self, name: String) -> HaloFuture<'_, ActionResult>;
    fn cast_set_system(&self, system: String, req: SetSystemReq) -> HaloFuture<'_, ActionResult>;
    fn cast_list_secrets(&self, repo: Option<String>) -> HaloFuture<'_, Vec<SecretStatus>>;
    fn cast_put_secret(&self, req: PutSecretReq) -> HaloFuture<'_, ActionResult>;
    fn cast_delete_secret(
        &self,
        name: String,
        repo: Option<String>,
    ) -> HaloFuture<'_, ActionResult>;

    // warp
    fn warp_snapshot(&self) -> HaloFuture<'_, WarpSnapshot>;
    fn warp_kill_ssh(&self, req: KillSshReq) -> HaloFuture<'_, ActionResult>;
    fn warp_stop_tunnel(&self, req: StopTunnelReq) -> HaloFuture<'_, ActionResult>;
    fn warp_stop_serve(&self, req: StopServeReq) -> HaloFuture<'_, ActionResult>;
    fn warp_accept_transfer(&self, req: TransferActionReq) -> HaloFuture<'_, ActionResult>;
    fn warp_reject_transfer(&self, req: TransferActionReq) -> HaloFuture<'_, ActionResult>;
    fn warp_recheck_posture(&self, req: PostureRecheckReq) -> HaloFuture<'_, ActionResult>;
    fn warp_mint_enroll_token(&self, req: MintEnrollTokenReq) -> HaloFuture<'_, MintedWarpToken>;
    fn warp_mint_service_token(&self, req: MintServiceTokenReq) -> HaloFuture<'_, MintedWarpToken>;
    fn warp_verify_audit(&self) -> HaloFuture<'_, AuditVerifyResult>;
    fn warp_ssh_recording(&self, session_id: String) -> HaloFuture<'_, SshRecording>;

    // gate
    fn gate_snapshot(&self) -> HaloFuture<'_, GateSnapshot>;
    fn gate_create_person(&self, req: CreatePersonReq) -> HaloFuture<'_, ActionResult>;
    fn gate_update_person(
        &self,
        name: String,
        req: UpdatePersonReq,
    ) -> HaloFuture<'_, ActionResult>;
    fn gate_create_group(&self, req: CreateGroupReq) -> HaloFuture<'_, ActionResult>;
    fn gate_create_token(&self, req: CreateGateTokenReq) -> HaloFuture<'_, CreatedGateToken>;
    fn gate_revoke_token(&self, jti: String) -> HaloFuture<'_, ActionResult>;
    fn gate_revoke_all_my_tokens(&self) -> HaloFuture<'_, ActionResult>;
    fn gate_upsert_policy(&self, req: UpsertPolicyReq) -> HaloFuture<'_, ActionResult>;
    fn gate_delete_policy(&self, group: String) -> HaloFuture<'_, ActionResult>;
    fn gate_add_redirect_url(
        &self,
        client: String,
        req: AddRedirectUrlReq,
    ) -> HaloFuture<'_, ActionResult>;

    // veco (strictly lazy per-tab endpoints)
    fn veco_overview(&self) -> HaloFuture<'_, VecoOverview>;
    fn veco_repo_summary(&self, repo: String) -> HaloFuture<'_, GitRepoSummary>;
    fn veco_create_repo(&self, req: CreateRepoReq) -> HaloFuture<'_, ActionResult>;
    fn veco_tree(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, RepoTreeView>;
    fn veco_blob(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, RepoBlobView>;
    fn veco_commits(
        &self,
        repo: String,
        git_ref: Option<String>,
    ) -> HaloFuture<'_, Vec<GitCommitItem>>;
    fn veco_commit_detail(&self, repo: String, sha: String) -> HaloFuture<'_, GitCommitItem>;
    fn veco_blame(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, Vec<BlameLine>>;
    fn veco_issues(&self, repo: String) -> HaloFuture<'_, Vec<GitIssue>>;
    fn veco_create_issue(&self, repo: String, req: CreateIssueReq) -> HaloFuture<'_, ActionResult>;
    fn veco_patches(&self, repo: String) -> HaloFuture<'_, Vec<GitPatch>>;
    fn veco_create_patch(&self, repo: String, req: CreatePatchReq) -> HaloFuture<'_, ActionResult>;
    fn veco_releases(&self, repo: String) -> HaloFuture<'_, Vec<GitRelease>>;
    fn veco_create_release(
        &self,
        repo: String,
        req: CreateReleaseReq,
    ) -> HaloFuture<'_, ActionResult>;
    fn veco_wiki(&self, repo: String) -> HaloFuture<'_, Vec<WikiPage>>;
    fn veco_save_wiki(&self, repo: String, req: SaveWikiReq) -> HaloFuture<'_, ActionResult>;
    fn veco_mirrors(&self, repo: String) -> HaloFuture<'_, Vec<MirrorLink>>;
    fn veco_radicle(&self, repo: String) -> HaloFuture<'_, RadicleRepoState>;
    fn veco_settings(&self, repo: String) -> HaloFuture<'_, RepoSettingsView>;
    fn veco_replay_webhook(&self, repo: String, hook_id: String) -> HaloFuture<'_, ActionResult>;
    fn veco_search(&self, query: String) -> HaloFuture<'_, Vec<SearchHit>>;
    fn veco_restore_trash(&self, id: String) -> HaloFuture<'_, ActionResult>;
    fn veco_purge_trash(&self, id: String) -> HaloFuture<'_, ActionResult>;
    fn veco_acl_audit(&self) -> HaloFuture<'_, Vec<AclAuditEntry>>;
    fn veco_doctor(&self) -> HaloFuture<'_, DoctorReport>;
    fn veco_create_pat(&self, req: CreatePatReq) -> HaloFuture<'_, CreatedPat>;
}

/// Deterministic in-memory mock implementing `HaloApi` for pure Rust store tests.
#[derive(Clone)]
pub struct MockHaloApi {
    pub state: Arc<Mutex<MockState>>,
}

pub struct MockState {
    pub app: AppKind,
    pub identity: Identity,
    pub ssh_keys: Vec<SshKeyItem>,
    pub info: StatusSnapshot,
    pub silo: SiloOverview,
    pub silo_keys: Vec<S3KeySummary>,
    pub bank: BankOverview,
    pub bank_tokens: Vec<IssuedToken>,
    pub cast: CastOverview,
    pub cast_builders: BuildersState,
    pub warp: WarpSnapshot,
    pub gate: GateSnapshot,
    pub veco: VecoOverview,
    pub calls: Vec<String>,
}

impl Default for MockState {
    fn default() -> Self {
        let mut roles = std::collections::BTreeSet::new();
        roles.insert("admin".to_owned());
        Self {
            app: AppKind::Info,
            identity: Identity {
                user: Some("alice".to_owned()),
                roles,
            },
            ssh_keys: vec![SshKeyItem {
                id: "k1".to_owned(),
                title: "laptop".to_owned(),
                fingerprint: "SHA256:testfp".to_owned(),
                key_type: "ssh-ed25519".to_owned(),
                public_key: None,
                created_at: Some("2026-12-01T00:00:00Z".to_owned()),
                last_used_at: None,
            }],
            info: StatusSnapshot {
                now: 1_796_635_000,
                ..Default::default()
            },
            silo: SiloOverview {
                buckets: Vec::new(),
                cluster: halo_protocol::silo::SiloClusterStatus {
                    readyz: ReadyzInfo {
                        status: "ok".to_owned(),
                        service: "silo".to_owned(),
                        version: "0.1.4".to_owned(),
                        checks: serde_json::json!({}),
                    },
                    bucket_count: 0,
                    total_used_bytes: 0,
                },
            },
            silo_keys: Vec::new(),
            bank: BankOverview::default(),
            bank_tokens: Vec::new(),
            cast: CastOverview::default(),
            cast_builders: BuildersState::default(),
            warp: WarpSnapshot::default(),
            gate: GateSnapshot::default(),
            veco: VecoOverview::default(),
            calls: Vec::new(),
        }
    }
}

impl MockHaloApi {
    pub fn new(app: AppKind) -> Self {
        let state = MockState {
            app,
            ..Default::default()
        };
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    fn record(&self, name: &str) {
        self.state.lock().unwrap().calls.push(name.to_owned());
    }
}

impl HaloApi for MockHaloApi {
    fn session(&self) -> HaloFuture<'_, SessionInfo> {
        self.record("session");
        let st = self.state.lock().unwrap();
        let res = SessionInfo {
            app: st.app,
            identity: st.identity.clone(),
            is_admin: st.identity.is_admin_for(st.app),
            csrf_token: "mock-csrf".to_owned(),
            login_url: "/oauth2/start".to_owned(),
            sign_out_url: "/oauth2/sign_out".to_owned(),
            version: "0.1.0".to_owned(),
        };
        Box::pin(async move { Ok(res) })
    }

    fn list_ssh_keys(&self) -> HaloFuture<'_, Vec<SshKeyItem>> {
        self.record("list_ssh_keys");
        let keys = self.state.lock().unwrap().ssh_keys.clone();
        Box::pin(async move { Ok(keys) })
    }

    fn add_ssh_key(&self, req: CreateSshKeyReq) -> HaloFuture<'_, SshKeyItem> {
        self.record("add_ssh_key");
        let mut st = self.state.lock().unwrap();
        let item = SshKeyItem {
            id: format!("k{}", st.ssh_keys.len() + 1),
            title: req.title,
            fingerprint: "SHA256:newfp".to_owned(),
            key_type: "ssh-ed25519".to_owned(),
            public_key: Some(req.public_key),
            created_at: Some("2026-12-13T00:00:00Z".to_owned()),
            last_used_at: None,
        };
        st.ssh_keys.push(item.clone());
        Box::pin(async move { Ok(item) })
    }

    fn delete_ssh_key(&self, id: String) -> HaloFuture<'_, ActionResult> {
        self.record("delete_ssh_key");
        self.state.lock().unwrap().ssh_keys.retain(|k| k.id != id);
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "SSH key deleted".to_owned(),
                redirect: None,
            })
        })
    }

    fn info_snapshot(&self) -> HaloFuture<'_, StatusSnapshot> {
        self.record("info_snapshot");
        let snap = self.state.lock().unwrap().info.clone();
        Box::pin(async move { Ok(snap) })
    }

    fn info_dump_action(
        &self,
        action: DumpAction,
        req: DumpChangeRequest,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("info_dump_action");
        let mut st = self.state.lock().unwrap();
        match action {
            DumpAction::Add => {
                st.info.targets.insert(
                    req.name.clone(),
                    halo_protocol::info::DumpTarget {
                        kind: req.kind.unwrap_or_else(|| "btrbk".to_owned()),
                        host: req.host,
                        user: req.user,
                        repository: req.repository,
                        keep: req.keep,
                        state: Some("active".to_owned()),
                        ..Default::default()
                    },
                );
            }
            DumpAction::Remove => {
                if let Some(t) = st.info.targets.get_mut(&req.name) {
                    t.state = Some("removed".to_owned());
                }
            }
            DumpAction::Forget => {
                st.info.targets.remove(&req.name);
            }
            DumpAction::Disk => {
                if let Some(t) = st.info.targets.get_mut(&req.name) {
                    t.disk = req.disk;
                    t.confirm = req.confirm;
                }
            }
        }
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "updated dump target".to_owned(),
                redirect: None,
            })
        })
    }

    fn silo_overview(&self) -> HaloFuture<'_, SiloOverview> {
        self.record("silo_overview");
        let ov = self.state.lock().unwrap().silo.clone();
        Box::pin(async move { Ok(ov) })
    }

    fn silo_bucket_config(&self, bucket: String) -> HaloFuture<'_, BucketConfig> {
        self.record("silo_bucket_config");
        Box::pin(async move {
            Ok(BucketConfig {
                name: bucket,
                versioning: "Disabled".to_owned(),
                ..Default::default()
            })
        })
    }

    fn silo_create_bucket(&self, req: CreateBucketReq) -> HaloFuture<'_, ActionResult> {
        self.record("silo_create_bucket");
        self.state
            .lock()
            .unwrap()
            .silo
            .buckets
            .push(halo_protocol::silo::BucketSummary {
                name: req.name,
                owner_sub: Some("alice".to_owned()),
                created_at: None,
                objects: Some(0),
                size_bytes: Some(0),
                public_read: req.public_read,
                versioning: Some("Disabled".to_owned()),
                quota_bytes: req.quota_bytes,
            });
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "bucket created".to_owned(),
                redirect: None,
            })
        })
    }

    fn silo_update_bucket(
        &self,
        _bucket: String,
        _req: UpdateBucketReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("silo_update_bucket");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "bucket updated".to_owned(),
                redirect: None,
            })
        })
    }

    fn silo_delete_bucket(&self, bucket: String) -> HaloFuture<'_, ActionResult> {
        self.record("silo_delete_bucket");
        self.state
            .lock()
            .unwrap()
            .silo
            .buckets
            .retain(|b| b.name != bucket);
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "bucket deleted".to_owned(),
                redirect: None,
            })
        })
    }

    fn silo_list_objects(
        &self,
        bucket: String,
        prefix: String,
        _token: Option<String>,
    ) -> HaloFuture<'_, ObjectListResult> {
        self.record("silo_list_objects");
        Box::pin(async move {
            Ok(ObjectListResult {
                bucket,
                prefix,
                ..Default::default()
            })
        })
    }

    fn silo_object_stat(&self, bucket: String, key: String) -> HaloFuture<'_, ObjectStat> {
        self.record("silo_object_stat");
        Box::pin(async move {
            Ok(ObjectStat {
                bucket,
                key,
                content_type: "application/octet-stream".to_owned(),
                ..Default::default()
            })
        })
    }

    fn silo_delete_objects(
        &self,
        _bucket: String,
        req: BatchDeleteReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("silo_delete_objects");
        let n = req.keys.len();
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: format!("deleted {n} object(s)"),
                redirect: None,
            })
        })
    }

    fn silo_presign(&self, req: PresignReq) -> HaloFuture<'_, ShareLink> {
        self.record("silo_presign");
        Box::pin(async move {
            Ok(ShareLink {
                url: format!("https://silo.example/{}/{}", req.bucket, req.key),
                expires_at: 1_800_000_000,
                ttl_seconds: req.ttl_seconds,
                method: req.method,
            })
        })
    }

    fn silo_put_lifecycle(
        &self,
        _bucket: String,
        _req: LifecyclePutReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("silo_put_lifecycle");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "lifecycle updated".to_owned(),
                redirect: None,
            })
        })
    }

    fn silo_list_keys(&self) -> HaloFuture<'_, Vec<S3KeySummary>> {
        self.record("silo_list_keys");
        let keys = self.state.lock().unwrap().silo_keys.clone();
        Box::pin(async move { Ok(keys) })
    }

    fn silo_create_key(&self, req: CreateAccessKeyReq) -> HaloFuture<'_, CreatedAccessKey> {
        self.record("silo_create_key");
        let mut st = self.state.lock().unwrap();
        let id = format!("SILOKEY{}", st.silo_keys.len() + 1);
        st.silo_keys.push(S3KeySummary {
            access_key_id: id.clone(),
            owner_sub: "alice".to_owned(),
            name: req.name.clone(),
            revoked: false,
            ephemeral: false,
            scopes: req.scopes,
            created_at: Some("2026-12-13T00:00:00Z".to_owned()),
            last_used_at: None,
            expires_at: None,
        });
        Box::pin(async move {
            Ok(CreatedAccessKey {
                access_key_id: id,
                secret_access_key: "mock-secret".to_owned(),
                name: req.name,
                expires_at: None,
            })
        })
    }

    fn silo_revoke_key(&self, access_key_id: String) -> HaloFuture<'_, ActionResult> {
        self.record("silo_revoke_key");
        if let Some(k) = self
            .state
            .lock()
            .unwrap()
            .silo_keys
            .iter_mut()
            .find(|k| k.access_key_id == access_key_id)
        {
            k.revoked = true;
        }
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "key revoked".to_owned(),
                redirect: None,
            })
        })
    }

    fn bank_overview(&self) -> HaloFuture<'_, BankOverview> {
        self.record("bank_overview");
        let ov = self.state.lock().unwrap().bank.clone();
        Box::pin(async move { Ok(ov) })
    }

    fn bank_paths(
        &self,
        _cache: String,
        _state: Option<String>,
        _query: Option<String>,
        page: usize,
    ) -> HaloFuture<'_, PathListResult> {
        self.record("bank_paths");
        Box::pin(async move {
            Ok(PathListResult {
                page,
                total_pages: 1,
                ..Default::default()
            })
        })
    }

    fn bank_create_cache(&self, req: CreateCacheReq) -> HaloFuture<'_, ActionResult> {
        self.record("bank_create_cache");
        self.state
            .lock()
            .unwrap()
            .bank
            .caches
            .push(halo_protocol::bank::CacheSummary {
                name: req.name,
                is_public: req.is_public,
                ..Default::default()
            });
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "cache created".to_owned(),
                redirect: None,
            })
        })
    }

    fn bank_delete_cache(&self, cache: String) -> HaloFuture<'_, ActionResult> {
        self.record("bank_delete_cache");
        self.state
            .lock()
            .unwrap()
            .bank
            .caches
            .retain(|c| c.name != cache);
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "cache deleted".to_owned(),
                redirect: None,
            })
        })
    }

    fn bank_put_pin(&self, req: PutPinReq) -> HaloFuture<'_, ActionResult> {
        self.record("bank_put_pin");
        let mut st = self.state.lock().unwrap();
        st.bank
            .pins
            .retain(|p| !(p.cache == req.cache && p.name == req.name));
        st.bank.pins.push(halo_protocol::bank::PinEntry {
            name: req.name,
            store_path: req.store_path,
            cache: req.cache,
            source: "api".to_owned(),
            updated_at: "2026-12-13T00:00:00Z".to_owned(),
            updated_by: Some("alice".to_owned()),
            closure_count: 1,
        });
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "pin saved".to_owned(),
                redirect: None,
            })
        })
    }

    fn bank_delete_pin(&self, cache: String, name: String) -> HaloFuture<'_, ActionResult> {
        self.record("bank_delete_pin");
        self.state
            .lock()
            .unwrap()
            .bank
            .pins
            .retain(|p| !(p.cache == cache && p.name == name));
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "pin removed".to_owned(),
                redirect: None,
            })
        })
    }

    fn bank_list_tokens(&self) -> HaloFuture<'_, Vec<IssuedToken>> {
        self.record("bank_list_tokens");
        let tokens = self.state.lock().unwrap().bank_tokens.clone();
        Box::pin(async move { Ok(tokens) })
    }

    fn bank_create_token(&self, req: CreateBankTokenReq) -> HaloFuture<'_, CreatedBankToken> {
        self.record("bank_create_token");
        let mut st = self.state.lock().unwrap();
        let id = format!("bt-{}", st.bank_tokens.len() + 1);
        st.bank_tokens.push(IssuedToken {
            id: id.clone(),
            cache: req.cache.clone(),
            sub: req.sub.clone(),
            access: req.access.clone(),
            validity: req.validity,
            created_at: "2026-12-13T00:00:00Z".to_owned(),
            expires_at: None,
            revoked: false,
        });
        Box::pin(async move {
            Ok(CreatedBankToken {
                id,
                token: "mock-bank-jwt".to_owned(),
                sub: req.sub,
                cache: req.cache,
                access: req.access,
            })
        })
    }

    fn bank_revoke_token(&self, id: String) -> HaloFuture<'_, ActionResult> {
        self.record("bank_revoke_token");
        if let Some(t) = self
            .state
            .lock()
            .unwrap()
            .bank_tokens
            .iter_mut()
            .find(|t| t.id == id)
        {
            t.revoked = true;
        }
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "token revoked".to_owned(),
                redirect: None,
            })
        })
    }

    fn bank_trigger_gc(&self) -> HaloFuture<'_, ActionResult> {
        self.record("bank_trigger_gc");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "GC started".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_overview(&self) -> HaloFuture<'_, CastOverview> {
        self.record("cast_overview");
        let ov = self.state.lock().unwrap().cast.clone();
        Box::pin(async move { Ok(ov) })
    }

    fn cast_run_detail(&self, run_id: String) -> HaloFuture<'_, RunDetail> {
        self.record("cast_run_detail");
        let mut detail = RunDetail::default();
        detail.run.id = run_id;
        detail.run.status = "succeeded".to_owned();
        Box::pin(async move { Ok(detail) })
    }

    fn cast_trigger_run(&self, _req: TriggerRunReq) -> HaloFuture<'_, ActionResult> {
        self.record("cast_trigger_run");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "run queued".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_cancel_run(&self, _run_id: String) -> HaloFuture<'_, ActionResult> {
        self.record("cast_cancel_run");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "run cancelled".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_restart_run(&self, _run_id: String) -> HaloFuture<'_, ActionResult> {
        self.record("cast_restart_run");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "run restarted".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_restart_job(&self, _job_id: String) -> HaloFuture<'_, ActionResult> {
        self.record("cast_restart_job");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "job restarted".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_retry_publication(&self, _pub_id: String) -> HaloFuture<'_, ActionResult> {
        self.record("cast_retry_publication");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "publication requeued".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_job_log(&self, _job_id: String) -> HaloFuture<'_, String> {
        self.record("cast_job_log");
        Box::pin(async move { Ok("building derivation...\ndone\n".to_owned()) })
    }

    fn cast_builders(&self) -> HaloFuture<'_, BuildersState> {
        self.record("cast_builders");
        let b = self.state.lock().unwrap().cast_builders.clone();
        Box::pin(async move { Ok(b) })
    }

    fn cast_save_builder(&self, _req: BuilderInput) -> HaloFuture<'_, ActionResult> {
        self.record("cast_save_builder");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "builder saved".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_delete_builder(&self, _name: String) -> HaloFuture<'_, ActionResult> {
        self.record("cast_delete_builder");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "builder deleted".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_check_builder(&self, _name: String) -> HaloFuture<'_, ActionResult> {
        self.record("cast_check_builder");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "builder healthy".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_refresh_hostkey(&self, _name: String) -> HaloFuture<'_, ActionResult> {
        self.record("cast_refresh_hostkey");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "hostkey refreshed".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_set_system(&self, _system: String, _req: SetSystemReq) -> HaloFuture<'_, ActionResult> {
        self.record("cast_set_system");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "system assignment updated".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_list_secrets(&self, _repo: Option<String>) -> HaloFuture<'_, Vec<SecretStatus>> {
        self.record("cast_list_secrets");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn cast_put_secret(&self, _req: PutSecretReq) -> HaloFuture<'_, ActionResult> {
        self.record("cast_put_secret");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "secret saved".to_owned(),
                redirect: None,
            })
        })
    }

    fn cast_delete_secret(
        &self,
        _name: String,
        _repo: Option<String>,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("cast_delete_secret");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "secret removed".to_owned(),
                redirect: None,
            })
        })
    }

    fn warp_snapshot(&self) -> HaloFuture<'_, WarpSnapshot> {
        self.record("warp_snapshot");
        let snap = self.state.lock().unwrap().warp.clone();
        Box::pin(async move { Ok(snap) })
    }

    fn warp_kill_ssh(&self, _req: KillSshReq) -> HaloFuture<'_, ActionResult> {
        self.record("warp_kill_ssh");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "SSH session terminated".to_owned(),
                redirect: None,
            })
        })
    }

    fn warp_stop_tunnel(&self, _req: StopTunnelReq) -> HaloFuture<'_, ActionResult> {
        self.record("warp_stop_tunnel");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "tunnel stopped".to_owned(),
                redirect: None,
            })
        })
    }

    fn warp_stop_serve(&self, _req: StopServeReq) -> HaloFuture<'_, ActionResult> {
        self.record("warp_stop_serve");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "serve stopped".to_owned(),
                redirect: None,
            })
        })
    }

    fn warp_accept_transfer(&self, _req: TransferActionReq) -> HaloFuture<'_, ActionResult> {
        self.record("warp_accept_transfer");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "transfer accepted".to_owned(),
                redirect: None,
            })
        })
    }

    fn warp_reject_transfer(&self, _req: TransferActionReq) -> HaloFuture<'_, ActionResult> {
        self.record("warp_reject_transfer");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "transfer rejected".to_owned(),
                redirect: None,
            })
        })
    }

    fn warp_recheck_posture(&self, _req: PostureRecheckReq) -> HaloFuture<'_, ActionResult> {
        self.record("warp_recheck_posture");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "posture recheck dispatched".to_owned(),
                redirect: None,
            })
        })
    }

    fn warp_mint_enroll_token(&self, _req: MintEnrollTokenReq) -> HaloFuture<'_, MintedWarpToken> {
        self.record("warp_mint_enroll_token");
        Box::pin(async move {
            Ok(MintedWarpToken {
                kind: "enroll-token".to_owned(),
                token: "warp-enroll-mock".to_owned(),
                control_url: Some("https://warp.bresilla.com".to_owned()),
                ..Default::default()
            })
        })
    }

    fn warp_mint_service_token(&self, req: MintServiceTokenReq) -> HaloFuture<'_, MintedWarpToken> {
        self.record("warp_mint_service_token");
        Box::pin(async move {
            Ok(MintedWarpToken {
                kind: req.kind,
                token: "warp-service-mock".to_owned(),
                relay_url: req.url.clone(),
                edge_url: req.url,
                ..Default::default()
            })
        })
    }

    fn warp_verify_audit(&self) -> HaloFuture<'_, AuditVerifyResult> {
        self.record("warp_verify_audit");
        Box::pin(async move {
            Ok(AuditVerifyResult {
                ok: true,
                events_checked: 42,
                broken_at: None,
                message: "hash chain intact".to_owned(),
            })
        })
    }

    fn warp_ssh_recording(&self, session_id: String) -> HaloFuture<'_, SshRecording> {
        self.record("warp_ssh_recording");
        Box::pin(async move {
            Ok(SshRecording {
                session_id,
                format: "asciicast-v2".to_owned(),
                content: "{}".to_owned(),
            })
        })
    }

    fn gate_snapshot(&self) -> HaloFuture<'_, GateSnapshot> {
        self.record("gate_snapshot");
        let snap = self.state.lock().unwrap().gate.clone();
        Box::pin(async move { Ok(snap) })
    }

    fn gate_create_person(&self, _req: CreatePersonReq) -> HaloFuture<'_, ActionResult> {
        self.record("gate_create_person");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "person created".to_owned(),
                redirect: None,
            })
        })
    }

    fn gate_update_person(
        &self,
        _name: String,
        _req: UpdatePersonReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("gate_update_person");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "person updated".to_owned(),
                redirect: None,
            })
        })
    }

    fn gate_create_group(&self, _req: CreateGroupReq) -> HaloFuture<'_, ActionResult> {
        self.record("gate_create_group");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "group created".to_owned(),
                redirect: None,
            })
        })
    }

    fn gate_create_token(&self, req: CreateGateTokenReq) -> HaloFuture<'_, CreatedGateToken> {
        self.record("gate_create_token");
        Box::pin(async move {
            Ok(CreatedGateToken {
                jti: "jti-mock".to_owned(),
                token: "pq-jws-mock".to_owned(),
                sub: req.sub,
                alg: req.alg.unwrap_or_else(|| "ML-DSA-65".to_owned()),
                expires_at: 1_800_000_000,
            })
        })
    }

    fn gate_revoke_token(&self, _jti: String) -> HaloFuture<'_, ActionResult> {
        self.record("gate_revoke_token");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "token revoked".to_owned(),
                redirect: None,
            })
        })
    }

    fn gate_revoke_all_my_tokens(&self) -> HaloFuture<'_, ActionResult> {
        self.record("gate_revoke_all_my_tokens");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "all tokens revoked".to_owned(),
                redirect: None,
            })
        })
    }

    fn gate_upsert_policy(&self, _req: UpsertPolicyReq) -> HaloFuture<'_, ActionResult> {
        self.record("gate_upsert_policy");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "policy saved".to_owned(),
                redirect: None,
            })
        })
    }

    fn gate_delete_policy(&self, _group: String) -> HaloFuture<'_, ActionResult> {
        self.record("gate_delete_policy");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "policy deleted".to_owned(),
                redirect: None,
            })
        })
    }

    fn gate_add_redirect_url(
        &self,
        _client: String,
        _req: AddRedirectUrlReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("gate_add_redirect_url");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "redirect URL added".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_overview(&self) -> HaloFuture<'_, VecoOverview> {
        self.record("veco_overview");
        let ov = self.state.lock().unwrap().veco.clone();
        Box::pin(async move { Ok(ov) })
    }

    fn veco_repo_summary(&self, repo: String) -> HaloFuture<'_, GitRepoSummary> {
        self.record("veco_repo_summary");
        let (owner, name) = repo
            .rsplit_once('/')
            .map(|(o, n)| (o.to_owned(), n.to_owned()))
            .unwrap_or_else(|| ("alice".to_owned(), repo.clone()));
        Box::pin(async move {
            Ok(GitRepoSummary {
                owner,
                name,
                full_name: repo,
                default_branch: "main".to_owned(),
                ..Default::default()
            })
        })
    }

    fn veco_create_repo(&self, req: CreateRepoReq) -> HaloFuture<'_, ActionResult> {
        self.record("veco_create_repo");
        let full = format!("{}/{}", req.owner, req.name);
        self.state.lock().unwrap().veco.repos.push(GitRepoSummary {
            owner: req.owner,
            name: req.name,
            full_name: full,
            description: req.description,
            default_branch: "main".to_owned(),
            private: req.private,
            ..Default::default()
        });
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "repository created".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_tree(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, RepoTreeView> {
        self.record("veco_tree");
        Box::pin(async move {
            Ok(RepoTreeView {
                repo,
                git_ref: git_ref.unwrap_or_else(|| "HEAD".to_owned()),
                path,
                entries: Vec::new(),
                readme_html: None,
            })
        })
    }

    fn veco_blob(
        &self,
        repo: String,
        git_ref: Option<String>,
        path: String,
    ) -> HaloFuture<'_, RepoBlobView> {
        self.record("veco_blob");
        Box::pin(async move {
            Ok(RepoBlobView {
                repo,
                git_ref: git_ref.unwrap_or_else(|| "HEAD".to_owned()),
                path,
                size: 0,
                is_binary: false,
                raw_text: Some(String::new()),
                highlighted_html: None,
                markdown_html: None,
            })
        })
    }

    fn veco_commits(
        &self,
        _repo: String,
        _git_ref: Option<String>,
    ) -> HaloFuture<'_, Vec<GitCommitItem>> {
        self.record("veco_commits");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_commit_detail(&self, _repo: String, sha: String) -> HaloFuture<'_, GitCommitItem> {
        self.record("veco_commit_detail");
        Box::pin(async move {
            Ok(GitCommitItem {
                short_sha: sha.chars().take(8).collect(),
                sha,
                ..Default::default()
            })
        })
    }

    fn veco_blame(
        &self,
        _repo: String,
        _git_ref: Option<String>,
        _path: String,
    ) -> HaloFuture<'_, Vec<BlameLine>> {
        self.record("veco_blame");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_issues(&self, _repo: String) -> HaloFuture<'_, Vec<GitIssue>> {
        self.record("veco_issues");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_create_issue(
        &self,
        _repo: String,
        _req: CreateIssueReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("veco_create_issue");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "issue opened".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_patches(&self, _repo: String) -> HaloFuture<'_, Vec<GitPatch>> {
        self.record("veco_patches");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_create_patch(
        &self,
        _repo: String,
        _req: CreatePatchReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("veco_create_patch");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "patch opened".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_releases(&self, _repo: String) -> HaloFuture<'_, Vec<GitRelease>> {
        self.record("veco_releases");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_create_release(
        &self,
        _repo: String,
        _req: CreateReleaseReq,
    ) -> HaloFuture<'_, ActionResult> {
        self.record("veco_create_release");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "release created".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_wiki(&self, _repo: String) -> HaloFuture<'_, Vec<WikiPage>> {
        self.record("veco_wiki");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_save_wiki(&self, _repo: String, _req: SaveWikiReq) -> HaloFuture<'_, ActionResult> {
        self.record("veco_save_wiki");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "wiki saved".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_mirrors(&self, _repo: String) -> HaloFuture<'_, Vec<MirrorLink>> {
        self.record("veco_mirrors");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_radicle(&self, _repo: String) -> HaloFuture<'_, RadicleRepoState> {
        self.record("veco_radicle");
        Box::pin(async move { Ok(RadicleRepoState::default()) })
    }

    fn veco_settings(&self, _repo: String) -> HaloFuture<'_, RepoSettingsView> {
        self.record("veco_settings");
        Box::pin(async move {
            Ok(RepoSettingsView {
                webhooks: Vec::new(),
                deploy_keys: Vec::new(),
                archived: false,
                private: false,
                default_branch: "main".to_owned(),
            })
        })
    }

    fn veco_replay_webhook(&self, _repo: String, _hook_id: String) -> HaloFuture<'_, ActionResult> {
        self.record("veco_replay_webhook");
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "webhook replayed".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_search(&self, _query: String) -> HaloFuture<'_, Vec<SearchHit>> {
        self.record("veco_search");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_restore_trash(&self, id: String) -> HaloFuture<'_, ActionResult> {
        self.record("veco_restore_trash");
        self.state.lock().unwrap().veco.trash.retain(|t| t.id != id);
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "repository restored".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_purge_trash(&self, id: String) -> HaloFuture<'_, ActionResult> {
        self.record("veco_purge_trash");
        self.state.lock().unwrap().veco.trash.retain(|t| t.id != id);
        Box::pin(async move {
            Ok(ActionResult {
                ok: true,
                message: "repository purged".to_owned(),
                redirect: None,
            })
        })
    }

    fn veco_acl_audit(&self) -> HaloFuture<'_, Vec<AclAuditEntry>> {
        self.record("veco_acl_audit");
        Box::pin(async move { Ok(Vec::new()) })
    }

    fn veco_doctor(&self) -> HaloFuture<'_, DoctorReport> {
        self.record("veco_doctor");
        Box::pin(async move {
            Ok(DoctorReport {
                ok: true,
                ..Default::default()
            })
        })
    }

    fn veco_create_pat(&self, req: CreatePatReq) -> HaloFuture<'_, CreatedPat> {
        self.record("veco_create_pat");
        Box::pin(async move {
            Ok(CreatedPat {
                id: "pat-1".to_owned(),
                name: req.name,
                token: "veco_pat_mock".to_owned(),
                scopes: req.scopes,
            })
        })
    }
}

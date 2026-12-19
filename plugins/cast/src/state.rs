//! Pure Rust state store for the `cast` CI builds, live logs, queues, rules, builders, and secrets plugin.

use crate::protocol::{
    AddRepoReq, ArtifactItem, AttemptObservation, BuilderInput, BuilderInspectResult,
    BuilderPolicy, BuildersState, CastAnalytics, CastMetrics, CastOverview, CastTokenItem,
    CastWebhookItem, CreateCastTokenReq, CreateCastWebhookReq, CreatedCastToken,
    DaemonSecretStatus, DispatchRunReq, FlakeInputsSnapshot, GcReport, GcReq,
    HostkeyCandidateResult, JobAttempt, LogSearchResponse, LogStreamEvent, PinClaim,
    ProbeBuilderReq, ProvenanceList, ProvenanceVerifyReq, ProvenanceVerifyResult,
    PutDaemonSecretsReq, PutSecretReq, RepoRefsPage, RepoRulesConfig, RepoSettingsPayload,
    RestartRunReq, RetryFailedPublicationsReq, RunCompareResult, RunDetail, RunManifest,
    RunSummary, ScheduleEntry, SecretStatus, SetRepoCachesReq, SetRunPriorityReq, SetSystemReq,
    ToggleRepoReq, TransferPinReq, TriggerRefReq, TriggerRepoReq, TriggerRunReq, UpdateRepoReq,
    WebhookDeliveryItem, is_valid_secret_name,
};
use halo_core::{HaloTransport, HaloTransportExt, format::validate_slug};
use halo_protocol::{ActionResult, UiError, routes::encode_segment};
use std::collections::BTreeMap;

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
pub struct CastStore {
    pub overview: LoadState<CastOverview>,
    pub status_filter: String,
    pub repo_filter: String,
    pub repo_runs: BTreeMap<String, Vec<RunSummary>>,
    pub repo_refs: BTreeMap<String, RepoRefsPage>,
    pub repo_flake_inputs: BTreeMap<String, FlakeInputsSnapshot>,
    pub repo_schedules: BTreeMap<String, Vec<ScheduleEntry>>,
    pub active_run: LoadState<RunDetail>,
    pub active_manifests: LoadState<Vec<RunManifest>>,
    pub job_attempts: BTreeMap<String, Vec<JobAttempt>>,
    pub attempt_observations: BTreeMap<String, Vec<AttemptObservation>>,
    pub job_provenance: BTreeMap<String, ProvenanceList>,
    pub repo_settings: LoadState<RepoSettingsPayload>,
    pub repo_settings_for: String,
    pub active_log_job: Option<String>,
    pub active_log_kind: Option<String>,
    pub log_buffer: String,
    pub log_truncated: bool,
    pub log_streaming: bool,
    pub builders: LoadState<BuildersState>,
    pub builder_inspects: BTreeMap<String, BuilderInspectResult>,
    pub hostkey_candidates: BTreeMap<String, HostkeyCandidateResult>,
    pub builder_policies: BTreeMap<String, BuilderPolicy>,
    pub pins: LoadState<Vec<PinClaim>>,
    pub metrics: LoadState<CastMetrics>,
    pub analytics: LoadState<CastAnalytics>,
    pub tokens: LoadState<Vec<CastTokenItem>>,
    pub webhooks: LoadState<Vec<CastWebhookItem>>,
    pub daemon_secrets: LoadState<Vec<DaemonSecretStatus>>,
    pub secrets: LoadState<Vec<SecretStatus>>,
    pub secrets_scope: String,
}

fn repo_url_prefix(full_name: &str) -> Result<String, UiError> {
    crate::protocol::repo_path(full_name)
        .map(|path| format!("/bff/v1/cast/repos/{path}"))
        .ok_or_else(|| UiError::bad_request("invalid repository path"))
}

#[derive(Default)]
pub struct Folder {
    pub children: BTreeMap<String, Folder>,
    pub count: usize,
}

impl Folder {
    pub fn insert(&mut self, owner: &str) {
        let mut node = self;
        node.count += 1;
        for segment in owner.split('/') {
            node = node.children.entry(segment.to_owned()).or_default();
            node.count += 1;
        }
    }

    pub fn contains(path: &str, owner: &str) -> bool {
        path.is_empty()
            || owner == path
            || owner.strip_prefix(path).is_some_and(|s| s.starts_with('/'))
    }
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
                self.log_buffer.push_str(&chunk);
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

    pub async fn load_overview<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if self.overview.data().is_none() {
            self.overview = LoadState::Loading;
        }
        match api.get_json::<CastOverview>("/bff/v1/cast/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => {
                if self.overview.data().is_none() {
                    self.overview = LoadState::Error(err);
                }
            }
        }
    }

    /// Background refresh that preserves already-loaded state so mounted drawers stay open.
    pub async fn refresh<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if let Ok(ov) = api
            .get_json::<CastOverview>("/bff/v1/cast/overview?fresh=1")
            .await
        {
            self.overview = LoadState::Ready(ov);
        }
    }

    pub async fn load_run<T: HaloTransport + ?Sized>(&mut self, api: &T, run_id: String) {
        let same_run = self.active_run.data().is_some_and(|d| d.run.id == run_id);
        if !same_run {
            self.active_run = LoadState::Loading;
            self.active_manifests = LoadState::Idle;
        }
        let url = format!("/bff/v1/cast/runs/{}", encode_segment(&run_id));
        match api.get_json::<RunDetail>(&url).await {
            Ok(d) => self.active_run = LoadState::Ready(d),
            Err(err) => self.active_run = LoadState::Error(err),
        }
    }

    pub async fn load_repo_runs<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        branch: Option<&str>,
    ) {
        let Ok(prefix) = repo_url_prefix(repo) else {
            return;
        };
        let mut url = format!("{prefix}/runs");
        if let Some(b) = branch.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("?branch=");
            url.push_str(&encode_segment(b));
        }
        if let Ok(runs) = api.get_json::<Vec<RunSummary>>(&url).await {
            self.repo_runs.insert(repo.to_owned(), runs);
        }
    }

    pub async fn dispatch_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: DispatchRunReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("{}/dispatch", repo_url_prefix(repo)?);
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        self.load_repo_runs(api, repo, None).await;
        Ok(res)
    }

    pub async fn trigger_ref<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: TriggerRefReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("{}/triggers", repo_url_prefix(repo)?);
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        self.load_repo_runs(api, repo, None).await;
        Ok(res)
    }

    pub async fn load_run_manifests<T: HaloTransport + ?Sized>(&mut self, api: &T, run_id: &str) {
        self.active_manifests = LoadState::Loading;
        let url = format!("/bff/v1/cast/runs/{}/manifests", encode_segment(run_id));
        match api.get_json::<Vec<RunManifest>>(&url).await {
            Ok(m) => self.active_manifests = LoadState::Ready(m),
            Err(err) => self.active_manifests = LoadState::Error(err),
        }
    }

    pub async fn load_job_artifacts<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        job_id: &str,
    ) -> Result<Vec<ArtifactItem>, UiError> {
        let url = format!("/bff/v1/cast/jobs/{}/artifacts", encode_segment(job_id));
        api.get_json(&url).await
    }

    pub async fn load_job_attempts<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        job_id: &str,
    ) -> Result<Vec<JobAttempt>, UiError> {
        let url = format!("/bff/v1/cast/jobs/{}/attempts", encode_segment(job_id));
        let attempts: Vec<JobAttempt> = api.get_json(&url).await?;
        self.job_attempts
            .insert(job_id.to_owned(), attempts.clone());
        Ok(attempts)
    }

    pub async fn load_attempt_observations<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        attempt_id: &str,
    ) -> Result<Vec<AttemptObservation>, UiError> {
        self.load_attempt_observations_for_job(api, attempt_id, None)
            .await
    }

    pub async fn load_attempt_observations_for_job<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        attempt_id: &str,
        job_id: Option<&str>,
    ) -> Result<Vec<AttemptObservation>, UiError> {
        let mut url = format!(
            "/bff/v1/cast/attempts/{}/observations",
            encode_segment(attempt_id)
        );
        if let Some(jid) = job_id.filter(|s| !s.is_empty()) {
            url.push_str("?job_id=");
            url.push_str(&encode_segment(jid));
        }
        let obs: Vec<AttemptObservation> = api.get_json(&url).await?;
        self.attempt_observations
            .insert(attempt_id.to_owned(), obs.clone());
        Ok(obs)
    }

    pub async fn trigger_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: TriggerRepoReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("{}/trigger", repo_url_prefix(repo)?);
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_overview(api).await;
        self.load_repo_runs(api, repo, None).await;
        Ok(res)
    }

    pub async fn update_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        req: UpdateRepoReq,
    ) -> Result<ActionResult, UiError> {
        let url = repo_url_prefix(repo)?;
        let res: ActionResult = api.patch_json(&url, &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn load_repo_refs<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<RepoRefsPage, UiError> {
        let url = format!("{}/refs?limit=200", repo_url_prefix(repo)?);
        let page: RepoRefsPage = api.get_json(&url).await?;
        self.repo_refs.insert(repo.to_owned(), page.clone());
        Ok(page)
    }

    pub async fn load_repo_flake_inputs<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<FlakeInputsSnapshot, UiError> {
        let url = format!("{}/flake-inputs", repo_url_prefix(repo)?);
        let snap: FlakeInputsSnapshot = api.get_json(&url).await?;
        self.repo_flake_inputs.insert(repo.to_owned(), snap.clone());
        Ok(snap)
    }

    pub async fn load_repo_schedules<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<Vec<ScheduleEntry>, UiError> {
        let url = format!("{}/schedules", repo_url_prefix(repo)?);
        let entries: Vec<ScheduleEntry> = api.get_json(&url).await?;
        self.repo_schedules.insert(repo.to_owned(), entries.clone());
        Ok(entries)
    }

    pub async fn schedule_action<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        name: &str,
        action: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "{}/schedules/{}/{}",
            repo_url_prefix(repo)?,
            encode_segment(name),
            action
        );
        let res: ActionResult = api.post_empty(&url).await?;
        let _ = self.load_repo_schedules(api, repo).await;
        if action == "fire" {
            self.refresh(api).await;
        }
        Ok(res)
    }

    pub async fn add_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: AddRepoReq,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_json("/bff/v1/cast/repos", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn toggle_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        enabled: bool,
    ) -> Result<ActionResult, UiError> {
        let url = repo_url_prefix(repo)?;
        let res: ActionResult = api.patch_json(&url, &ToggleRepoReq { enabled }).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn remove_repo<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        let url = repo_url_prefix(repo)?;
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn load_repo_rules<T: HaloTransport + ?Sized>(&mut self, api: &T, repo: &str) {
        if self.repo_settings_for != repo {
            self.repo_settings = LoadState::Loading;
            self.repo_settings_for = repo.to_owned();
        }
        let Ok(prefix) = repo_url_prefix(repo) else {
            self.repo_settings = LoadState::Error(UiError::bad_request("invalid repository path"));
            return;
        };
        let url = format!("{prefix}/rules");
        match api.get_json::<RepoSettingsPayload>(&url).await {
            Ok(s) => self.repo_settings = LoadState::Ready(s),
            Err(err) => self.repo_settings = LoadState::Error(err),
        }
    }

    pub async fn save_repo_rules<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        rules: RepoRulesConfig,
    ) -> Result<ActionResult, UiError> {
        let url = format!("{}/rules", repo_url_prefix(repo)?);
        let res: ActionResult = api.put_json(&url, &rules).await?;
        if let Ok(updated) = api.get_json::<RepoSettingsPayload>(&url).await {
            self.repo_settings = LoadState::Ready(updated);
        }
        Ok(res)
    }

    pub async fn set_repo_caches<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
        caches: Vec<String>,
    ) -> Result<ActionResult, UiError> {
        let prefix = repo_url_prefix(repo)?;
        let url = format!("{prefix}/caches");
        let res: ActionResult = api.put_json(&url, &SetRepoCachesReq { caches }).await?;
        if let Ok(updated) = api
            .get_json::<RepoSettingsPayload>(&format!("{prefix}/rules"))
            .await
        {
            self.repo_settings = LoadState::Ready(updated);
        }
        Ok(res)
    }

    pub async fn clear_repo_caches<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        repo: &str,
    ) -> Result<ActionResult, UiError> {
        let prefix = repo_url_prefix(repo)?;
        let url = format!("{prefix}/caches");
        let res: ActionResult = api.delete_json(&url).await?;
        if let Ok(updated) = api
            .get_json::<RepoSettingsPayload>(&format!("{prefix}/rules"))
            .await
        {
            self.repo_settings = LoadState::Ready(updated);
        }
        Ok(res)
    }

    pub async fn trigger_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: TriggerRunReq,
    ) -> Result<ActionResult, UiError> {
        if crate::protocol::split_repo(&req.repo).is_none() {
            return Err(UiError::bad_request("invalid repository path"));
        }
        let res: ActionResult = api.post_json("/bff/v1/cast/runs/trigger", &req).await?;
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn cancel_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        run_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/runs/{}/cancel", encode_segment(run_id));
        let res: ActionResult = api.post_empty(&url).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn cancel_all_runs<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_empty("/bff/v1/cast/runs/cancel-all").await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn restart_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        run_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/runs/{}/restart", encode_segment(run_id));
        let res: ActionResult = api.post_empty(&url).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn restart_run_with_options<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        run_id: &str,
        req: RestartRunReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/runs/{}/restart", encode_segment(run_id));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        run_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/runs/{}", encode_segment(run_id));
        let res: ActionResult = api.delete_json(&url).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn compare_runs<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        from: &str,
        to: &str,
    ) -> Result<RunCompareResult, UiError> {
        let url = format!(
            "/bff/v1/cast/runs/compare?from={}&to={}",
            encode_segment(from),
            encode_segment(to)
        );
        api.get_json(&url).await
    }

    pub async fn set_run_priority<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        run_id: &str,
        priority: i32,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/runs/{}/priority", encode_segment(run_id));
        let res: ActionResult = api.post_json(&url, &SetRunPriorityReq { priority }).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn restart_job<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        job_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/jobs/{}/restart", encode_segment(job_id));
        api.post_empty(&url).await
    }

    pub async fn cancel_job<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        job_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/jobs/{}/cancel", encode_segment(job_id));
        api.post_empty(&url).await
    }

    pub async fn load_job_provenance<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        job_id: &str,
    ) -> Result<ProvenanceList, UiError> {
        let url = format!("/bff/v1/cast/jobs/{}/provenance", encode_segment(job_id));
        let prov: ProvenanceList = api.get_json(&url).await?;
        self.job_provenance.insert(job_id.to_owned(), prov.clone());
        Ok(prov)
    }

    pub async fn verify_provenance<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        req: ProvenanceVerifyReq,
    ) -> Result<ProvenanceVerifyResult, UiError> {
        api.post_json("/bff/v1/cast/provenance/verify", &req).await
    }

    pub async fn retry_publication<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        pub_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/publications/{}/retry", encode_segment(pub_id));
        api.post_empty(&url).await
    }

    pub async fn override_publication<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        pub_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/cast/publications/{}/override",
            encode_segment(pub_id)
        );
        api.post_empty(&url).await
    }

    pub async fn retry_failed_publications<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: RetryFailedPublicationsReq,
    ) -> Result<ActionResult, UiError> {
        api.post_json("/bff/v1/cast/publications/retry-failed", &req)
            .await
    }

    pub async fn cancel_publication<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        pub_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/cast/publications/{}/cancel",
            encode_segment(pub_id)
        );
        api.post_empty(&url).await
    }

    pub async fn cancel_failed_publications<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: RetryFailedPublicationsReq,
    ) -> Result<ActionResult, UiError> {
        api.post_json("/bff/v1/cast/publications/cancel-failed", &req)
            .await
    }

    pub async fn job_log<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        job_id: &str,
    ) -> Result<String, UiError> {
        let url = format!("/bff/v1/cast/jobs/{}/log", encode_segment(job_id));
        api.request_text("GET", &url, None).await
    }

    pub async fn run_log<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        run_id: &str,
    ) -> Result<String, UiError> {
        let url = format!("/bff/v1/cast/runs/{}/log", encode_segment(run_id));
        api.request_text("GET", &url, None).await
    }

    pub async fn search_log<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        kind: &str,
        id: &str,
        query: &str,
    ) -> Result<LogSearchResponse, UiError> {
        let seg = if kind == "run" { "runs" } else { "jobs" };
        let url = format!(
            "/bff/v1/cast/{seg}/{}/log?q={}&limit=200",
            encode_segment(id),
            encode_segment(query)
        );
        api.get_json(&url).await
    }

    pub async fn load_builders<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if self.builders.data().is_none() {
            self.builders = LoadState::Loading;
        }
        match api.get_json::<BuildersState>("/bff/v1/cast/builders").await {
            Ok(b) => {
                for (name, pol) in &b.policies {
                    self.builder_policies.insert(name.clone(), pol.clone());
                }
                self.builders = LoadState::Ready(b);
            }
            Err(err) => {
                if self.builders.data().is_none() {
                    self.builders = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn save_builder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: BuilderInput,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) || req.address.trim().is_empty() {
            return Err(UiError::bad_request("invalid builder name or address"));
        }
        let res: ActionResult = api.post_json("/bff/v1/cast/builders", &req).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn delete_builder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}", encode_segment(name));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn check_builder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/check", encode_segment(name));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn update_builder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: BuilderInput,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) || req.address.trim().is_empty() {
            return Err(UiError::bad_request("invalid builder name or address"));
        }
        let url = format!("/bff/v1/cast/builders/{}", encode_segment(&req.name));
        let res: ActionResult = api.put_json(&url, &req).await?;
        self.hostkey_candidates.remove(&req.name);
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn refresh_hostkey<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<HostkeyCandidateResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/hostkey", encode_segment(name));
        let res: HostkeyCandidateResult = api.post_empty(&url).await?;
        if res.saved {
            self.hostkey_candidates.remove(name);
            self.load_builders(api).await;
        } else if !res.candidate.is_empty() {
            self.hostkey_candidates.insert(name.to_owned(), res.clone());
        }
        Ok(res)
    }

    pub async fn inspect_builder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<BuilderInspectResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/inspect", encode_segment(name));
        let res: BuilderInspectResult = api.post_empty(&url).await?;
        self.builder_inspects.insert(name.to_owned(), res.clone());
        Ok(res)
    }

    pub async fn load_builder_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<BuilderPolicy, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/policy", encode_segment(name));
        let pol: BuilderPolicy = api.get_json(&url).await?;
        self.builder_policies.insert(name.to_owned(), pol.clone());
        Ok(pol)
    }

    pub async fn save_builder_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        policy: BuilderPolicy,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/policy", encode_segment(name));
        let res: ActionResult = api.put_json(&url, &policy).await?;
        self.builder_policies.insert(name.to_owned(), policy);
        Ok(res)
    }

    pub async fn job_probe_builder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/job-probe", encode_segment(name));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn cancel_probe<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        system: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!(
            "/bff/v1/cast/builders/{}/probe/{}/cancel",
            encode_segment(name),
            encode_segment(system)
        );
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn load_pins<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if self.pins.data().is_none() {
            self.pins = LoadState::Loading;
        }
        match api.get_json::<Vec<PinClaim>>("/bff/v1/cast/pins").await {
            Ok(p) => self.pins = LoadState::Ready(p),
            Err(err) => {
                if self.pins.data().is_none() {
                    self.pins = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn delete_pin<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        key: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/pins/{}", encode_segment(key));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_pins(api).await;
        Ok(res)
    }

    pub async fn transfer_pin<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        key: &str,
        repo: String,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/pins/{}/transfer", encode_segment(key));
        let res: ActionResult = api.post_json(&url, &TransferPinReq { repo }).await?;
        self.load_pins(api).await;
        Ok(res)
    }

    pub async fn load_metrics<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if self.metrics.data().is_none() {
            self.metrics = LoadState::Loading;
        }
        match api.get_json::<CastMetrics>("/bff/v1/cast/metrics").await {
            Ok(m) => self.metrics = LoadState::Ready(m),
            Err(err) => {
                if self.metrics.data().is_none() {
                    self.metrics = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn probe_builder<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        req: ProbeBuilderReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/probe", encode_segment(name));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn set_system<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        system: String,
        req: SetSystemReq,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/systems/{}", encode_segment(&system));
        let res: ActionResult = api.put_json(&url, &req).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn verify_system<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        system: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/systems/{}/verify", encode_segment(system));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn test_system<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        system: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/systems/{}/test", encode_segment(system));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn load_daemon_secrets<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if self.daemon_secrets.data().is_none() {
            self.daemon_secrets = LoadState::Loading;
        }
        match api
            .get_json::<Vec<DaemonSecretStatus>>("/bff/v1/cast/daemon-secrets")
            .await
        {
            Ok(s) => self.daemon_secrets = LoadState::Ready(s),
            Err(err) => {
                if self.daemon_secrets.data().is_none() {
                    self.daemon_secrets = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn save_daemon_secrets<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        values: BTreeMap<String, String>,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api
            .put_json(
                "/bff/v1/cast/daemon-secrets",
                &PutDaemonSecretsReq { values },
            )
            .await?;
        self.load_daemon_secrets(api).await;
        Ok(res)
    }

    pub async fn delete_daemon_secret<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/daemon-secrets/{}", encode_segment(name));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_daemon_secrets(api).await;
        Ok(res)
    }

    pub async fn load_secrets<T: HaloTransport + ?Sized>(&mut self, api: &T, repo: Option<String>) {
        let normalized = repo
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != "global")
            .map(str::to_owned);
        let scope_changed = self.secrets_scope != normalized.as_deref().unwrap_or("");
        if self.secrets.data().is_none() || scope_changed {
            self.secrets = LoadState::Loading;
        }
        self.secrets_scope = normalized.clone().unwrap_or_default();
        let url = match &normalized {
            Some(r) => format!("/bff/v1/cast/secrets?repo={}", encode_segment(r)),
            None => "/bff/v1/cast/secrets".to_owned(),
        };
        match api.get_json::<Vec<SecretStatus>>(&url).await {
            Ok(s) => self.secrets = LoadState::Ready(s),
            Err(err) => self.secrets = LoadState::Error(err),
        }
    }

    pub async fn put_secret<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: PutSecretReq,
    ) -> Result<ActionResult, UiError> {
        if !is_valid_secret_name(req.name.trim()) {
            return Err(UiError::bad_request(
                "secret name must be uppercase [A-Z][A-Z0-9_]*",
            ));
        }
        if req.value.is_empty() {
            return Err(UiError::bad_request("secret value is required"));
        }
        if req.refs.iter().all(|r| r.trim().is_empty()) {
            return Err(UiError::bad_request(
                "at least one ref glob (e.g. main, v*, or *) is required",
            ));
        }
        let repo = req.repo.clone();
        let res: ActionResult = api.put_json("/bff/v1/cast/secrets", &req).await?;
        self.load_secrets(api, repo).await;
        Ok(res)
    }

    pub async fn set_builder_draining<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        draining: bool,
    ) -> Result<ActionResult, UiError> {
        let action = if draining { "drain" } else { "undrain" };
        let url = format!("/bff/v1/cast/builders/{}/{}", encode_segment(name), action);
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn delete_system<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        system: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/systems/{}", encode_segment(system));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_builders(api).await;
        Ok(res)
    }

    pub async fn load_analytics_overview<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        days: Option<u64>,
    ) {
        if self.analytics.data().is_none() {
            self.analytics = LoadState::Loading;
        }
        let mut url = "/bff/v1/cast/analytics/overview".to_owned();
        if let Some(d) = days {
            url.push_str(&format!("?days={d}"));
        }
        match api.get_json::<CastAnalytics>(&url).await {
            Ok(a) => self.analytics = LoadState::Ready(a),
            Err(err) => {
                if self.analytics.data().is_none() {
                    self.analytics = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn load_tokens<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if self.tokens.data().is_none() {
            self.tokens = LoadState::Loading;
        }
        match api
            .get_json::<Vec<CastTokenItem>>("/bff/v1/cast/tokens")
            .await
        {
            Ok(t) => self.tokens = LoadState::Ready(t),
            Err(err) => {
                if self.tokens.data().is_none() {
                    self.tokens = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn create_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateCastTokenReq,
    ) -> Result<CreatedCastToken, UiError> {
        let created: CreatedCastToken = api.post_json("/bff/v1/cast/tokens", &req).await?;
        self.load_tokens(api).await;
        Ok(created)
    }

    pub async fn revoke_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        jti: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/tokens/{}", encode_segment(jti));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_tokens(api).await;
        Ok(res)
    }

    pub async fn run_gc<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        dry_run: bool,
    ) -> Result<GcReport, UiError> {
        api.post_json("/bff/v1/cast/gc", &GcReq { dry_run }).await
    }

    pub async fn load_webhooks<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        if self.webhooks.data().is_none() {
            self.webhooks = LoadState::Loading;
        }
        match api
            .get_json::<Vec<CastWebhookItem>>("/bff/v1/cast/webhooks")
            .await
        {
            Ok(w) => self.webhooks = LoadState::Ready(w),
            Err(err) => {
                if self.webhooks.data().is_none() {
                    self.webhooks = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn create_webhook<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateCastWebhookReq,
    ) -> Result<CastWebhookItem, UiError> {
        let item: CastWebhookItem = api.post_json("/bff/v1/cast/webhooks", &req).await?;
        self.load_webhooks(api).await;
        Ok(item)
    }

    pub async fn delete_webhook<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/webhooks/{}", encode_segment(id));
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_webhooks(api).await;
        Ok(res)
    }

    pub async fn test_webhook<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        id: &str,
    ) -> Result<WebhookDeliveryItem, UiError> {
        let url = format!("/bff/v1/cast/webhooks/{}/test", encode_segment(id));
        api.post_empty(&url).await
    }

    pub async fn delete_secret<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        repo: Option<String>,
    ) -> Result<ActionResult, UiError> {
        let scoped = repo
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != "global")
            .map(str::to_owned);
        let mut url = format!("/bff/v1/cast/secrets/{}", encode_segment(name));
        if let Some(ref r) = scoped {
            url.push_str("?repo=");
            url.push_str(&encode_segment(r));
        }
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_secrets(api, scoped).await;
        Ok(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::RepoSummary;
    use halo_core::MockHaloTransport;
    use halo_protocol::{Identity, ReadyzInfo, SessionInfo};
    use std::collections::BTreeSet;

    #[test]
    fn folder_counts_include_descendants_but_not_sibling_prefixes() {
        let mut root = Folder::default();
        for owner in ["alice", "alice/team/lib", "alice/team/cli", "alice/teams"] {
            root.insert(owner);
        }
        assert_eq!(root.children["alice"].count, 4);
        assert_eq!(root.children["alice"].children["team"].count, 2);
        assert!(Folder::contains("alice/team", "alice/team/lib"));
        assert!(Folder::contains("alice/team", "alice/team"));
        assert!(!Folder::contains("alice/team", "alice/teams"));
    }

    #[test]
    fn nested_git_urls_round_trip_through_cast_routes() {
        for url in [
            "https://veco.example/alice/team/libs/demo.git",
            "ssh://git@veco.example/alice/team/libs/demo/",
            "git@veco.example:alice/team/libs/demo",
        ] {
            let (owner, name) = crate::protocol::parse_repo_owner_name_from_url(url).unwrap();
            assert_eq!(owner, "alice/team/libs");
            assert_eq!(name, "demo");
            assert_eq!(
                repo_url_prefix(&format!("{owner}/{name}")).unwrap(),
                "/bff/v1/cast/repos/alice/team/libs/demo"
            );
        }
        assert_eq!(
            repo_url_prefix("alice/demo").unwrap(),
            "/bff/v1/cast/repos/alice/demo"
        );
        for invalid in [
            "alice",
            "alice/../demo",
            "/alice/demo",
            "alice//demo",
            "alice/demo/",
        ] {
            assert!(repo_url_prefix(invalid).is_err());
        }
    }

    #[test]
    fn nav_tabs_hide_builders_for_anonymous_and_non_admins() {
        let anon_tabs = crate::nav_tabs_for_session(None);
        assert_eq!(
            anon_tabs,
            vec![
                ("repos".to_owned(), "Repositories".to_owned()),
                ("queues".to_owned(), "Queues".to_owned()),
            ]
        );

        let user_session = SessionInfo {
            app: "cast".to_owned(),
            identity: Identity {
                user: Some("alice".to_owned()),
                roles: BTreeSet::new(),
            },
            is_admin: false,
            csrf_token: String::new(),
            login_url: String::new(),
            sign_out_url: String::new(),
            version: String::new(),
        };
        assert_eq!(crate::nav_tabs_for_session(Some(&user_session)).len(), 2);

        let mut roles = BTreeSet::new();
        roles.insert("build_admin".to_owned());
        let build_admin_session = SessionInfo {
            app: "cast".to_owned(),
            identity: Identity {
                user: Some("bob".to_owned()),
                roles,
            },
            is_admin: false,
            csrf_token: String::new(),
            login_url: String::new(),
            sign_out_url: String::new(),
            version: String::new(),
        };
        assert_eq!(
            crate::nav_tabs_for_session(Some(&build_admin_session)).len(),
            3
        );
    }

    #[test]
    fn refresh_preserves_loaded_state_without_blanking() {
        let mut store = CastStore {
            overview: LoadState::Ready(CastOverview {
                repos: vec![RepoSummary {
                    id: "r1".to_owned(),
                    full_name: "open/demo".to_owned(),
                    ..Default::default()
                }],
                runs: Vec::new(),
                readyz: ReadyzInfo::default(),
            }),
            ..Default::default()
        };
        let mock = MockHaloTransport::new();
        mock.push_err(
            "GET",
            "/bff/v1/cast/overview",
            UiError::upstream("temporary"),
        );

        {
            let fut = store.refresh(&mock);
            let waker = std::task::Waker::noop();
            let mut cx = std::task::Context::from_waker(waker);
            let mut pinned = std::pin::pin!(fut);
            assert!(matches!(
                pinned.as_mut().poll(&mut cx),
                std::task::Poll::Ready(())
            ));
        }
        assert!(store.overview.data().is_some());
    }
}

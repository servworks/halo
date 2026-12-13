//! Pure Rust state store for the `cast` CI builds, live logs, builders, and secrets plugin.

use crate::protocol::{
    BuilderInput, BuildersState, CastOverview, LogStreamEvent, PutSecretReq, RunDetail, RunSummary,
    SecretStatus, SetSystemReq, TriggerRunReq,
};
use halo_core::{
    HaloTransport, HaloTransportExt,
    format::{strip_ansi, validate_namespace_path, validate_slug},
};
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

    pub async fn load_overview<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        self.overview = LoadState::Loading;
        match api.get_json::<CastOverview>("/bff/v1/cast/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    pub async fn load_run<T: HaloTransport + ?Sized>(&mut self, api: &T, run_id: String) {
        self.active_run = LoadState::Loading;
        let url = format!("/bff/v1/cast/runs/{}", encode_segment(&run_id));
        match api.get_json::<RunDetail>(&url).await {
            Ok(d) => self.active_run = LoadState::Ready(d),
            Err(err) => self.active_run = LoadState::Error(err),
        }
    }

    pub async fn trigger_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: TriggerRunReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_namespace_path(&req.repo) {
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
        self.load_overview(api).await;
        Ok(res)
    }

    pub async fn restart_run<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        run_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/runs/{}/restart", encode_segment(run_id));
        let res: ActionResult = api.post_empty(&url).await?;
        self.load_overview(api).await;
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

    pub async fn retry_publication<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        pub_id: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/publications/{}/retry", encode_segment(pub_id));
        api.post_empty(&url).await
    }

    pub async fn job_log<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        job_id: &str,
    ) -> Result<String, UiError> {
        let url = format!("/bff/v1/cast/jobs/{}/log", encode_segment(job_id));
        api.request_text("GET", &url, None).await
    }

    pub async fn load_builders<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        self.builders = LoadState::Loading;
        match api.get_json::<BuildersState>("/bff/v1/cast/builders").await {
            Ok(b) => self.builders = LoadState::Ready(b),
            Err(err) => self.builders = LoadState::Error(err),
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
        &self,
        api: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/check", encode_segment(name));
        api.post_empty(&url).await
    }

    pub async fn refresh_hostkey<T: HaloTransport + ?Sized>(
        &self,
        api: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/cast/builders/{}/hostkey", encode_segment(name));
        api.post_empty(&url).await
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

    pub async fn load_secrets<T: HaloTransport + ?Sized>(&mut self, api: &T, repo: Option<String>) {
        self.secrets = LoadState::Loading;
        let url = match repo {
            Some(r) if !r.is_empty() => format!("/bff/v1/cast/secrets?repo={}", encode_segment(&r)),
            _ => "/bff/v1/cast/secrets".to_owned(),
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
        if !validate_slug(&req.name) || req.value.is_empty() {
            return Err(UiError::bad_request("secret name and value are required"));
        }
        let repo = req.repo.clone();
        let res: ActionResult = api.put_json("/bff/v1/cast/secrets", &req).await?;
        self.load_secrets(api, repo).await;
        Ok(res)
    }

    pub async fn delete_secret<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: &str,
        repo: Option<String>,
    ) -> Result<ActionResult, UiError> {
        let mut url = format!("/bff/v1/cast/secrets/{}", encode_segment(name));
        if let Some(ref r) = repo
            && !r.is_empty()
        {
            url.push_str("?repo=");
            url.push_str(&encode_segment(r));
        }
        let res: ActionResult = api.delete_json(&url).await?;
        self.load_secrets(api, repo).await;
        Ok(res)
    }
}

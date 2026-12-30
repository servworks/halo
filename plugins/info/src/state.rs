//! Renderer-agnostic state store for the `info` status & dump-target dashboard.

use crate::protocol::{
    DumpAction, DumpChangeRequest, RcloneRemoteRequest, ServiceProbe, StatusProblem,
    StatusSnapshot, ViewLayout,
};
use halo_core::{
    HaloTransport, HaloTransportExt,
    format::{
        validate_host, validate_keep, validate_repository, validate_target_name, validate_user,
    },
};
use halo_protocol::{ActionResult, Flash, StatusTone, UiError, routes::encode_segment};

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
pub struct InfoStore {
    pub snapshot: LoadState<StatusSnapshot>,
    pub probes: Vec<ServiceProbe>,
    pub layout: ViewLayout,
    pub selected_section: String,
    pub selected_tab: String,
    pub problem_severity_filter: Option<StatusTone>,
    pub problem_host_filter: Option<String>,
    pub problem_topic_filter: Option<String>,
    pub last_refresh_error: Option<String>,
    pub last_refreshed_at: Option<i64>,
    pub last_flash: Option<Flash>,
}

impl InfoStore {
    pub fn new() -> Self {
        Self {
            snapshot: LoadState::Idle,
            probes: Vec::new(),
            layout: ViewLayout::Machine,
            selected_section: "hive".to_owned(),
            selected_tab: "overview".to_owned(),
            problem_severity_filter: None,
            problem_host_filter: None,
            problem_topic_filter: None,
            last_refresh_error: None,
            last_refreshed_at: None,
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
                self.problem_severity_filter
                    .is_none_or(|sev| p.state == sev)
                    && self
                        .problem_host_filter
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

    pub async fn refresh<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if self.snapshot.data().is_none() {
            self.snapshot = LoadState::Loading;
        }
        match transport
            .get_json::<StatusSnapshot>("/bff/v1/info/snapshot")
            .await
        {
            Ok(snap) => {
                self.last_refreshed_at = Some(snap.now);
                self.last_refresh_error = None;
                self.snapshot = LoadState::Ready(snap);
            }
            Err(err) => {
                self.last_refresh_error = Some(err.message.clone());
                if self.snapshot.data().is_none() {
                    self.snapshot = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn refresh_probes<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if let Ok(list) = transport
            .get_json::<Vec<ServiceProbe>>("/bff/v1/info/probes")
            .await
        {
            self.probes = list;
        }
    }

    pub async fn submit_dump<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        action: DumpAction,
        req: DumpChangeRequest,
    ) -> Result<ActionResult, UiError> {
        Self::validate_dump_request(&action, &req)?;
        let act = match action {
            DumpAction::Add => "add",
            DumpAction::Disk => "disk",
            DumpAction::Remove => "remove",
            DumpAction::Forget => "forget",
            DumpAction::Trigger => "trigger",
        };
        let path = format!("/bff/v1/info/dump/{act}");
        let res: ActionResult = transport.post_json(&path, &req).await?;
        self.last_flash = Some(if res.ok {
            Flash::success(&res.message)
        } else {
            Flash::error(&res.message)
        });
        self.refresh(transport).await;
        Ok(res)
    }

    pub async fn save_rclone_remote<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: RcloneRemoteRequest,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = transport
            .post_json("/bff/v1/info/rclone/save", &req)
            .await?;
        self.last_flash = Some(if res.ok {
            Flash::success(&res.message)
        } else {
            Flash::error(&res.message)
        });
        self.refresh(transport).await;
        Ok(res)
    }

    pub async fn delete_rclone_remote<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        name: &str,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/info/rclone/{}", encode_segment(name.trim()));
        let res: ActionResult = transport.delete_json(&path).await?;
        self.last_flash = Some(if res.ok {
            Flash::success(&res.message)
        } else {
            Flash::error(&res.message)
        });
        self.refresh(transport).await;
        Ok(res)
    }
}

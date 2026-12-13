//! Pooled Cast HTTP client with base64-decoding SSE log proxy, %2F-safe nested repos, and native builder APIs.

use crate::cache::{BffCache, TokenFileLoader};
use crate::clients::{
    fetch_readyz, proxy_add_ssh_key, proxy_delete_ssh_key, proxy_list_ssh_keys,
    send_json_with_token, send_text_with_token,
};
use crate::error::{BffError, BffResult};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::StreamExt;
use halo_protocol::{
    ActionResult, CreateSshKeyReq, SshKeyItem,
    cast::{
        ArtifactItem, BuilderInput, BuilderSummary, BuildersState, CapabilityRecord, CastOverview,
        EvalWarning, JobDetail, JobPublication, LogStreamEvent, PutSecretReq, RepoSummary,
        RunDetail, RunSummary, RunTrigger, SecretStatus, SetSystemReq, SystemAssignment,
        TriggerRunReq,
    },
    routes::{encode_repo_id, encode_segment},
};
use reqwest::Method;
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::time::Duration;

pub struct CastBackend {
    http: reqwest::Client,
    base_url: String,
    token: TokenFileLoader,
    cache: BffCache,
}

impl CastBackend {
    pub fn new(
        http: reqwest::Client,
        base_url: String,
        token: TokenFileLoader,
        cache: BffCache,
    ) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            token,
            cache,
        }
    }

    pub async fn overview(&self) -> BffResult<CastOverview> {
        const KEY: &str = "cast:overview";
        if let Some(ov) = self.cache.get_json::<CastOverview>(KEY).await {
            return Ok(ov);
        }
        let repos_url = format!("{}/api/v1/repos", self.base_url);
        let runs_url = format!("{}/api/v1/runs", self.base_url);
        let (repos_val, runs_val, readyz) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &repos_url,
                None,
                &[],
            ),
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &runs_url,
                None,
                &[],
            ),
            fetch_readyz(&self.http, &self.base_url, "cast"),
        );

        let repos = repos_val
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("repos").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(parse_repo_summary)
            .collect();

        let runs = runs_val
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("runs").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(parse_run_summary)
            .collect();

        let ov = CastOverview {
            repos,
            runs,
            readyz,
        };
        self.cache.put_json(KEY, &ov).await;
        Ok(ov)
    }

    pub async fn run_detail(&self, run_id: &str) -> BffResult<RunDetail> {
        let url = format!("{}/api/v1/runs/{}", self.base_url, encode_segment(run_id));
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &[]).await?;
        let run = parse_run_summary(val.clone());
        let jobs = val
            .get("jobs")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|j| parse_job_detail(j, &self.base_url))
            .collect();
        let eval_warnings =
            parse_warnings(val.get("eval_warnings").or_else(|| val.get("evalWarnings")));
        Ok(RunDetail {
            run,
            jobs,
            eval_warnings,
        })
    }

    pub async fn trigger_run(&self, req: &TriggerRunReq) -> BffResult<ActionResult> {
        let encoded_repo = encode_repo_id(&req.repo);
        let url = format!("{}/api/v1/repos/{encoded_repo}/trigger", self.base_url);
        let body = serde_json::json!({
            "branch": req.branch,
            "commit": req.commit,
        });
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("run triggered for {}", req.repo),
            redirect: None,
        })
    }

    pub async fn cancel_run(&self, run_id: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/runs/{}/cancel",
            self.base_url,
            encode_segment(run_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &[]).await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("run {run_id} cancelled"),
            redirect: None,
        })
    }

    pub async fn restart_run(&self, run_id: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/runs/{}/restart",
            self.base_url,
            encode_segment(run_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &[]).await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("run {run_id} restarted"),
            redirect: None,
        })
    }

    pub async fn restart_job(&self, job_id: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/jobs/{}/restart",
            self.base_url,
            encode_segment(job_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &[]).await?;
        self.cache.invalidate("cast:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("job {job_id} restarted"),
            redirect: None,
        })
    }

    pub async fn retry_publication(&self, pub_id: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/publications/{}/retry",
            self.base_url,
            encode_segment(pub_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &[]).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("publication {pub_id} requeued"),
            redirect: None,
        })
    }

    pub async fn job_log(&self, job_id: &str) -> BffResult<String> {
        let url = format!(
            "{}/api/v1/jobs/{}/log",
            self.base_url,
            encode_segment(job_id)
        );
        send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &[]).await
    }

    /// Proxies Cast's base64-encoded SSE log stream and emits decoded UTF-8 `LogStreamEvent` frames.
    pub async fn stream_log_sse(
        &self,
        kind: &str,
        id: &str,
    ) -> BffResult<Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>> + use<>>>
    {
        let path = if kind == "run" {
            format!(
                "{}/api/v1/runs/{}/log/stream",
                self.base_url,
                encode_segment(id)
            )
        } else {
            format!(
                "{}/api/v1/jobs/{}/log/stream",
                self.base_url,
                encode_segment(id)
            )
        };
        let mut req = self.http.get(&path).header("accept", "text/event-stream");
        if let Some(bearer) = self.token.get() {
            req = req.bearer_auth(bearer);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("log stream connect failed: {e}")))?;
        if !resp.status().is_success() {
            let st = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(st, &text));
        }

        let mut byte_stream = resp.bytes_stream();
        let stream = async_stream::stream! {
            let mut buf = String::new();
            let mut event_name = String::new();
            let mut data_lines: Vec<String> = Vec::new();
            while let Some(item) = byte_stream.next().await {
                let Ok(bytes) = item else {
                    let ev = LogStreamEvent::Error { error: "upstream stream closed".to_owned() };
                    yield Ok(SseEvent::default().event("error").data(serde_json::to_string(&ev).unwrap_or_default()));
                    break;
                };
                buf.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(nl) = buf.find('\n') {
                    let line = buf[..nl].trim_end_matches('\r').to_owned();
                    buf.drain(..=nl);
                    if line.is_empty() {
                        if !data_lines.is_empty() || !event_name.is_empty() {
                            let data = data_lines.join("\n");
                            if let Some(decoded) = decode_cast_sse_frame(&event_name, &data) {
                                let json = serde_json::to_string(&decoded).unwrap_or_default();
                                yield Ok(SseEvent::default().event("log").data(json));
                            }
                            event_name.clear();
                            data_lines.clear();
                        }
                    } else if let Some(rest) = line.strip_prefix("event:") {
                        event_name = rest.trim().to_owned();
                    } else if let Some(rest) = line.strip_prefix("data:") {
                        data_lines.push(rest.trim_start().to_owned());
                    }
                }
            }
        };
        Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
    }

    pub async fn builders(&self) -> BffResult<BuildersState> {
        let builders_url = format!("{}/api/v1/builders", self.base_url);
        let systems_url = format!("{}/api/v1/systems", self.base_url);
        let (builders_res, systems_res) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &builders_url,
                None,
                &[],
            ),
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &systems_url,
                None,
                &[],
            ),
        );
        let builders: Vec<BuilderSummary> = builders_res
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("builders").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(parse_builder)
            .collect();

        let systems: Vec<SystemAssignment> = systems_res
            .ok()
            .and_then(|v| {
                v.as_array()
                    .or_else(|| v.get("systems").and_then(|a| a.as_array()))
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|s| SystemAssignment {
                id: s
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                system: s
                    .get("system")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                builder_name: s
                    .get("builder_name")
                    .or_else(|| s.get("builder"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
            })
            .collect();

        let mut capabilities: BTreeMap<String, BTreeMap<String, CapabilityRecord>> =
            BTreeMap::new();
        for b in &builders {
            let cap_url = format!(
                "{}/api/v1/builders/{}/capabilities",
                self.base_url,
                encode_segment(&b.name)
            );
            if let Ok(val) = send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &cap_url,
                None,
                &[],
            )
            .await
                && let Some(arr) = val
                    .as_array()
                    .or_else(|| val.get("capabilities").and_then(|a| a.as_array()))
            {
                let mut map = BTreeMap::new();
                for c in arr {
                    let sys = c
                        .get("system")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned();
                    if !sys.is_empty() {
                        map.insert(
                            sys.clone(),
                            CapabilityRecord {
                                system: sys,
                                status: c
                                    .get("status")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("unknown")
                                    .to_owned(),
                                ready: c.get("ready").and_then(|v| v.as_bool()).unwrap_or(false),
                                current: c
                                    .get("current")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false),
                                error: c.get("error").and_then(|v| v.as_str()).map(str::to_owned),
                            },
                        );
                    }
                }
                capabilities.insert(b.name.clone(), map);
            }
        }

        Ok(BuildersState {
            builders,
            systems,
            capabilities,
        })
    }

    pub async fn save_builder(&self, req: &BuilderInput) -> BffResult<ActionResult> {
        let url = format!("{}/api/v1/builders", self.base_url);
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        let _ = send_text_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{}' saved", req.name),
            redirect: None,
        })
    }

    pub async fn delete_builder(&self, name: &str) -> BffResult<ActionResult> {
        let url = format!("{}/api/v1/builders/{}", self.base_url, encode_segment(name));
        let _ =
            send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &[]).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{name}' deleted"),
            redirect: None,
        })
    }

    pub async fn check_builder(&self, name: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/builders/{}/check",
            self.base_url,
            encode_segment(name)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &[]).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{name}' check completed"),
            redirect: None,
        })
    }

    pub async fn refresh_hostkey(&self, name: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/builders/{}/hostkey",
            self.base_url,
            encode_segment(name)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::POST, &url, None, &[]).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("builder '{name}' hostkey updated"),
            redirect: None,
        })
    }

    pub async fn set_system(&self, system: &str, req: &SetSystemReq) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/systems/{}",
            self.base_url,
            encode_segment(system)
        );
        let body =
            serde_json::json!({ "builder": req.builder_name, "builder_name": req.builder_name });
        let _ = send_text_with_token(&self.http, &self.token, Method::PUT, &url, Some(&body), &[])
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("assigned {system} -> {}", req.builder_name),
            redirect: None,
        })
    }

    pub async fn list_secrets(&self, repo: Option<&str>) -> BffResult<Vec<SecretStatus>> {
        let url = match repo.filter(|r| !r.is_empty()) {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets",
                self.base_url,
                encode_repo_id(r)
            ),
            None => format!("{}/api/v1/secrets", self.base_url),
        };
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &[])
                .await
                .unwrap_or_else(|_| serde_json::json!([]));
        let arr = val
            .as_array()
            .or_else(|| val.get("secrets").and_then(|a| a.as_array()))
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .map(|s| SecretStatus {
                name: s
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                scope: repo.unwrap_or("global").to_owned(),
                updated_at: s
                    .get("updated_at")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                saved: true,
            })
            .collect())
    }

    pub async fn put_secret(&self, req: &PutSecretReq) -> BffResult<ActionResult> {
        let url = match req.repo.as_deref().filter(|r| !r.is_empty()) {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets/{}",
                self.base_url,
                encode_repo_id(r),
                encode_segment(&req.name)
            ),
            None => format!(
                "{}/api/v1/secrets/{}",
                self.base_url,
                encode_segment(&req.name)
            ),
        };
        let body = serde_json::json!({ "value": req.value });
        let _ = send_text_with_token(&self.http, &self.token, Method::PUT, &url, Some(&body), &[])
            .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("secret '{}' saved", req.name),
            redirect: None,
        })
    }

    pub async fn delete_secret(&self, name: &str, repo: Option<&str>) -> BffResult<ActionResult> {
        let url = match repo.filter(|r| !r.is_empty()) {
            Some(r) => format!(
                "{}/api/v1/repos/{}/secrets/{}",
                self.base_url,
                encode_repo_id(r),
                encode_segment(name)
            ),
            None => format!("{}/api/v1/secrets/{}", self.base_url, encode_segment(name)),
        };
        let _ =
            send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &[]).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("secret '{name}' deleted"),
            redirect: None,
        })
    }

    pub async fn list_ssh_keys(&self) -> BffResult<Vec<SshKeyItem>> {
        proxy_list_ssh_keys(&self.http, &self.token, &self.base_url, &[]).await
    }

    pub async fn add_ssh_key(&self, req: &CreateSshKeyReq) -> BffResult<SshKeyItem> {
        proxy_add_ssh_key(&self.http, &self.token, &self.base_url, req, &[]).await
    }

    pub async fn delete_ssh_key(&self, id: &str) -> BffResult<()> {
        proxy_delete_ssh_key(&self.http, &self.token, &self.base_url, id, &[]).await
    }
}

/// Decodes a Cast SSE log frame (base64-encoded `data` chunks) into a clean `LogStreamEvent`.
pub fn decode_cast_sse_frame(event_name: &str, data: &str) -> Option<LogStreamEvent> {
    match event_name {
        "reset" => {
            let v: serde_json::Value = serde_json::from_str(data).unwrap_or_default();
            Some(LogStreamEvent::Reset {
                offset: v.get("offset").and_then(|n| n.as_u64()).unwrap_or(0) as usize,
                truncated: v
                    .get("truncated")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false),
            })
        }
        "data" | "" => {
            let decoded = STANDARD
                .decode(data.trim())
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_else(|_| data.to_owned());
            Some(LogStreamEvent::Data { chunk: decoded })
        }
        "done" => Some(LogStreamEvent::Done),
        "error" => {
            let v: serde_json::Value = serde_json::from_str(data).unwrap_or_default();
            let error = v
                .get("error")
                .and_then(|s| s.as_str())
                .unwrap_or(data)
                .to_owned();
            Some(LogStreamEvent::Error { error })
        }
        _ => None,
    }
}

fn str_field(v: &serde_json::Value, a: &str, b: &str) -> String {
    v.get(a)
        .or_else(|| v.get(b))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_owned()
}

fn opt_str_field(v: &serde_json::Value, a: &str, b: &str) -> Option<String> {
    v.get(a)
        .or_else(|| v.get(b))
        .and_then(|x| x.as_str())
        .map(str::to_owned)
}

fn parse_repo_summary(v: serde_json::Value) -> RepoSummary {
    let owner = str_field(&v, "owner", "namespace");
    let name = str_field(&v, "name", "repo");
    let full = opt_str_field(&v, "full_name", "fullName")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if owner.is_empty() {
                name.clone()
            } else {
                format!("{owner}/{name}")
            }
        });
    RepoSummary {
        id: str_field(&v, "id", "id"),
        forge: str_field(&v, "forge", "forge"),
        owner,
        name,
        full_name: full,
        url: str_field(&v, "url", "clone_url"),
        default_branch: str_field(&v, "default_branch", "defaultBranch"),
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true),
        private: v.get("private").and_then(|b| b.as_bool()).unwrap_or(false),
        poll_interval: v.get("poll_interval").and_then(|n| n.as_u64()).unwrap_or(0),
        created_at: str_field(&v, "created_at", "createdAt"),
    }
}

fn parse_run_summary(v: serde_json::Value) -> RunSummary {
    let trigger = v.get("trigger").map(|t| RunTrigger {
        kind: t
            .get("kind")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        manual: t.get("manual").and_then(|x| x.as_bool()).unwrap_or(false),
        tag: t.get("tag").and_then(|x| x.as_str()).map(str::to_owned),
        source: t.get("source").and_then(|x| x.as_str()).map(str::to_owned),
    });
    RunSummary {
        id: str_field(&v, "id", "id"),
        number: v.get("number").and_then(|n| n.as_i64()),
        repo_id: str_field(&v, "repo_id", "repoId"),
        repo: str_field(&v, "repo", "repo_name"),
        branch: str_field(&v, "branch", "ref"),
        commit: str_field(&v, "commit", "sha"),
        pr_number: v
            .get("pr_number")
            .or_else(|| v.get("prNumber"))
            .and_then(|n| n.as_i64()),
        status: str_field(&v, "status", "state"),
        priority: v.get("priority").and_then(|n| n.as_i64()).unwrap_or(0) as i32,
        created_at: str_field(&v, "created_at", "createdAt"),
        started_at: opt_str_field(&v, "started_at", "startedAt"),
        finished_at: opt_str_field(&v, "finished_at", "finishedAt"),
        eval_log_id: opt_str_field(&v, "eval_log_id", "evalLogId"),
        error: opt_str_field(&v, "error", "error"),
        trigger,
    }
}

fn parse_warnings(v: Option<&serde_json::Value>) -> Vec<EvalWarning> {
    v.and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|w| EvalWarning {
                    level: w
                        .get("level")
                        .and_then(|s| s.as_str())
                        .unwrap_or("warn")
                        .to_owned(),
                    message: w
                        .get("message")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    count: w.get("count").and_then(|n| n.as_u64()).unwrap_or(1) as u32,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_job_detail(v: serde_json::Value, _base_url: &str) -> JobDetail {
    let id = str_field(&v, "id", "id");
    let publications = v
        .get("publications")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|p| JobPublication {
                    id: str_field(p, "id", "id"),
                    target_cache: str_field(p, "target_cache", "targetCache"),
                    pin_name: opt_str_field(p, "pin_name", "pinName"),
                    status: str_field(p, "status", "status"),
                    attempts: p.get("attempts").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
                    last_error: opt_str_field(p, "last_error", "lastError"),
                    next_attempt_at: opt_str_field(p, "next_attempt_at", "nextAttemptAt"),
                })
                .collect()
        })
        .unwrap_or_default();
    let artifacts = v
        .get("artifacts")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .map(|a| {
                    let name = str_field(a, "name", "name");
                    ArtifactItem {
                        download_url: format!(
                            "/bff/v1/cast/jobs/{}/artifacts/{}",
                            encode_segment(&id),
                            encode_segment(&name)
                        ),
                        name,
                        size_bytes: a
                            .get("size_bytes")
                            .or_else(|| a.get("size"))
                            .and_then(|n| n.as_u64())
                            .unwrap_or(0),
                        content_type: opt_str_field(a, "content_type", "contentType"),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    JobDetail {
        id,
        run_id: str_field(&v, "run_id", "runId"),
        attr: str_field(&v, "attr", "attribute"),
        source_attr: opt_str_field(&v, "source_attr", "sourceAttr"),
        recipe: opt_str_field(&v, "recipe", "recipe"),
        system: str_field(&v, "system", "system"),
        status: str_field(&v, "status", "state"),
        cached: v.get("cached").and_then(|b| b.as_bool()).unwrap_or(false),
        builder: opt_str_field(&v, "builder", "builder"),
        drv_path: opt_str_field(&v, "drv_path", "drvPath"),
        outputs: v
            .get("outputs")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        publications,
        artifacts,
        pin: opt_str_field(&v, "pin", "pin"),
        started_at: opt_str_field(&v, "started_at", "startedAt"),
        finished_at: opt_str_field(&v, "finished_at", "finishedAt"),
        attempts: v.get("attempts").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
        log_id: opt_str_field(&v, "log_id", "logId"),
        error: opt_str_field(&v, "error", "error"),
        warnings: parse_warnings(v.get("warnings")),
    }
}

fn parse_builder(v: serde_json::Value) -> BuilderSummary {
    BuilderSummary {
        id: str_field(&v, "id", "id"),
        name: str_field(&v, "name", "name"),
        address: str_field(&v, "address", "host"),
        user: str_field(&v, "user", "user"),
        jobs: v
            .get("jobs")
            .or_else(|| v.get("max_jobs"))
            .and_then(|n| n.as_u64())
            .unwrap_or(1) as u32,
        speed: v
            .get("speed")
            .or_else(|| v.get("speed_factor"))
            .and_then(|n| n.as_u64())
            .unwrap_or(1) as u32,
        features: v
            .get("features")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        systems: v
            .get("systems")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true),
        host_key: str_field(&v, "host_key", "hostKey"),
        last_check: opt_str_field(&v, "last_check", "lastCheck"),
        last_error: opt_str_field(&v, "last_error", "lastError"),
    }
}

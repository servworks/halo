//! Versioned `/bff/v1/*` JSON + SSE routes for all 7 Servworks applications.

use crate::AppState;
use crate::auth::{check_same_origin, resolve_identity};
use crate::error::{BffError, BffResult};
use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use bytes::Bytes;
use halo_protocol::{
    ActionResult, AppKind, CreateSshKeyReq, Identity, SessionInfo, SshKeyItem,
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
    routes::decode_percent,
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
use serde::Deserialize;
use std::sync::Arc;

pub fn bff_router() -> Router<Arc<AppState>> {
    Router::new()
        // Shared session & SSH keys
        .route("/bff/v1/session", get(get_session))
        .route("/bff/v1/ssh-keys", get(list_ssh_keys).post(add_ssh_key))
        .route("/bff/v1/ssh-keys/{id}", delete(delete_ssh_key))
        // info
        .route("/bff/v1/info/snapshot", get(info_snapshot))
        .route("/bff/v1/info/dump/{action}", post(info_dump_action))
        // silo
        .route("/bff/v1/silo/overview", get(silo_overview))
        .route("/bff/v1/silo/buckets", post(silo_create_bucket))
        .route(
            "/bff/v1/silo/buckets/{bucket}",
            get(silo_bucket_config)
                .patch(silo_update_bucket)
                .delete(silo_delete_bucket),
        )
        .route(
            "/bff/v1/silo/buckets/{bucket}/objects",
            get(silo_list_objects),
        )
        .route(
            "/bff/v1/silo/buckets/{bucket}/objects/delete",
            post(silo_delete_objects),
        )
        .route(
            "/bff/v1/silo/buckets/{bucket}/object",
            get(silo_object_stat),
        )
        .route(
            "/bff/v1/silo/buckets/{bucket}/upload",
            post(silo_upload_object),
        )
        .route(
            "/bff/v1/silo/buckets/{bucket}/lifecycle",
            put(silo_put_lifecycle),
        )
        .route("/bff/v1/silo/presign", post(silo_presign))
        .route(
            "/bff/v1/silo/keys",
            get(silo_list_keys).post(silo_create_key),
        )
        .route("/bff/v1/silo/keys/{id}", delete(silo_revoke_key))
        // bank
        .route("/bff/v1/bank/overview", get(bank_overview))
        .route("/bff/v1/bank/caches", post(bank_create_cache))
        .route("/bff/v1/bank/caches/{cache}", delete(bank_delete_cache))
        .route("/bff/v1/bank/caches/{cache}/paths", get(bank_paths))
        .route("/bff/v1/bank/pins", put(bank_put_pin))
        .route("/bff/v1/bank/pins/{cache}/{name}", delete(bank_delete_pin))
        .route(
            "/bff/v1/bank/tokens",
            get(bank_list_tokens).post(bank_create_token),
        )
        .route("/bff/v1/bank/tokens/{id}", delete(bank_revoke_token))
        .route("/bff/v1/bank/gc", post(bank_trigger_gc))
        // cast
        .route("/bff/v1/cast/overview", get(cast_overview))
        .route("/bff/v1/cast/runs/trigger", post(cast_trigger_run))
        .route("/bff/v1/cast/runs/{id}", get(cast_run_detail))
        .route("/bff/v1/cast/runs/{id}/cancel", post(cast_cancel_run))
        .route("/bff/v1/cast/runs/{id}/restart", post(cast_restart_run))
        .route(
            "/bff/v1/cast/runs/{id}/log/stream",
            get(cast_run_log_stream),
        )
        .route("/bff/v1/cast/jobs/{id}/restart", post(cast_restart_job))
        .route("/bff/v1/cast/jobs/{id}/log", get(cast_job_log))
        .route(
            "/bff/v1/cast/jobs/{id}/log/stream",
            get(cast_job_log_stream),
        )
        .route(
            "/bff/v1/cast/publications/{id}/retry",
            post(cast_retry_publication),
        )
        .route(
            "/bff/v1/cast/builders",
            get(cast_builders).post(cast_save_builder),
        )
        .route("/bff/v1/cast/builders/{name}", delete(cast_delete_builder))
        .route(
            "/bff/v1/cast/builders/{name}/check",
            post(cast_check_builder),
        )
        .route(
            "/bff/v1/cast/builders/{name}/hostkey",
            post(cast_refresh_hostkey),
        )
        .route("/bff/v1/cast/systems/{system}", put(cast_set_system))
        .route(
            "/bff/v1/cast/secrets",
            get(cast_list_secrets).put(cast_put_secret),
        )
        .route("/bff/v1/cast/secrets/{name}", delete(cast_delete_secret))
        // warp
        .route("/bff/v1/warp/snapshot", get(warp_snapshot))
        .route("/bff/v1/warp/ssh/kill", post(warp_kill_ssh))
        .route("/bff/v1/warp/ssh/{id}/recording", get(warp_ssh_recording))
        .route("/bff/v1/warp/tunnels/stop", post(warp_stop_tunnel))
        .route("/bff/v1/warp/serves/stop", post(warp_stop_serve))
        .route("/bff/v1/warp/transfers/accept", post(warp_accept_transfer))
        .route("/bff/v1/warp/transfers/reject", post(warp_reject_transfer))
        .route("/bff/v1/warp/posture/recheck", post(warp_recheck_posture))
        .route("/bff/v1/warp/enroll-tokens", post(warp_mint_enroll_token))
        .route("/bff/v1/warp/service-tokens", post(warp_mint_service_token))
        .route("/bff/v1/warp/audit/verify", post(warp_verify_audit))
        // gate
        .route("/bff/v1/gate/snapshot", get(gate_snapshot))
        .route("/bff/v1/gate/persons", post(gate_create_person))
        .route(
            "/bff/v1/gate/persons/{name}",
            axum::routing::patch(gate_update_person),
        )
        .route("/bff/v1/gate/groups", post(gate_create_group))
        .route("/bff/v1/gate/tokens", post(gate_create_token))
        .route(
            "/bff/v1/gate/tokens/revoke-all",
            post(gate_revoke_all_my_tokens),
        )
        .route("/bff/v1/gate/tokens/{jti}", delete(gate_revoke_token))
        .route("/bff/v1/gate/policies", put(gate_upsert_policy))
        .route("/bff/v1/gate/policies/{group}", delete(gate_delete_policy))
        .route(
            "/bff/v1/gate/oauth2/{client}/redirects",
            post(gate_add_redirect_url),
        )
        // veco (lazy per-tab endpoints)
        .route("/bff/v1/veco/overview", get(veco_overview))
        .route("/bff/v1/veco/repos", post(veco_create_repo))
        .route("/bff/v1/veco/repo/{repo}/summary", get(veco_repo_summary))
        .route("/bff/v1/veco/repo/{repo}/tree", get(veco_tree))
        .route("/bff/v1/veco/repo/{repo}/blob", get(veco_blob))
        .route("/bff/v1/veco/repo/{repo}/commits", get(veco_commits))
        .route(
            "/bff/v1/veco/repo/{repo}/commit/{sha}",
            get(veco_commit_detail),
        )
        .route("/bff/v1/veco/repo/{repo}/blame", get(veco_blame))
        .route(
            "/bff/v1/veco/repo/{repo}/issues",
            get(veco_issues).post(veco_create_issue),
        )
        .route(
            "/bff/v1/veco/repo/{repo}/patches",
            get(veco_patches).post(veco_create_patch),
        )
        .route(
            "/bff/v1/veco/repo/{repo}/releases",
            get(veco_releases).post(veco_create_release),
        )
        .route(
            "/bff/v1/veco/repo/{repo}/releases/{tag}/assets",
            post(veco_upload_release_asset),
        )
        .route(
            "/bff/v1/veco/repo/{repo}/wiki",
            get(veco_wiki).post(veco_save_wiki),
        )
        .route("/bff/v1/veco/repo/{repo}/mirrors", get(veco_mirrors))
        .route("/bff/v1/veco/repo/{repo}/radicle", get(veco_radicle))
        .route("/bff/v1/veco/repo/{repo}/settings", get(veco_settings))
        .route(
            "/bff/v1/veco/repo/{repo}/webhooks/{hook_id}/replay",
            post(veco_replay_webhook),
        )
        .route("/bff/v1/veco/search", get(veco_search))
        .route("/bff/v1/veco/trash/{id}/restore", post(veco_restore_trash))
        .route("/bff/v1/veco/trash/{id}/purge", delete(veco_purge_trash))
        .route("/bff/v1/veco/acl/audit", get(veco_acl_audit))
        .route("/bff/v1/veco/doctor", get(veco_doctor))
        .route("/bff/v1/veco/tokens", post(veco_create_pat))
}

fn caller_identity(state: &AppState, headers: &HeaderMap) -> Identity {
    resolve_identity(headers, &state.config, state.oidc.as_deref())
}

fn require_signed_in(state: &AppState, headers: &HeaderMap) -> BffResult<Identity> {
    let id = caller_identity(state, headers);
    if !id.signed_in() {
        return Err(BffError::unauthorized("authentication required"));
    }
    Ok(id)
}

/// Guards mutating endpoints with signed-in identity, same-origin check, and `__Host-` CSRF token.
fn require_mutation(
    state: &AppState,
    headers: &HeaderMap,
    admin_only: bool,
) -> BffResult<Identity> {
    let id = require_signed_in(state, headers)?;
    if admin_only && !id.is_admin_for(state.config.app) {
        return Err(BffError::forbidden("administrator role required"));
    }
    if !check_same_origin(headers, &state.config) {
        return Err(BffError::forbidden("cross-origin mutation rejected"));
    }
    if !state.csrf.verify(headers, id.user.as_deref()) {
        return Err(BffError::forbidden("invalid or missing CSRF token"));
    }
    Ok(id)
}

async fn get_session(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let identity = caller_identity(&state, &headers);
    let (csrf_token, set_cookie) = state
        .csrf
        .token_and_cookie(&headers, identity.user.as_deref());
    let prefix = state
        .oidc
        .as_deref()
        .map(|o| o.prefix().to_owned())
        .unwrap_or_else(|| "/oauth2".to_owned());
    let payload = SessionInfo {
        app: state.config.app,
        is_admin: identity.is_admin_for(state.config.app),
        identity,
        csrf_token,
        login_url: format!("{prefix}/start?rd=/"),
        sign_out_url: format!("{prefix}/sign_out"),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(c) = set_cookie
        && let Ok(v) = HeaderValue::from_str(&c)
    {
        resp_headers.append(header::SET_COOKIE, v);
    }
    (resp_headers, Json(payload)).into_response()
}

async fn list_ssh_keys(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<SshKeyItem>>> {
    let id = require_signed_in(&state, &headers)?;
    let keys = match state.config.app {
        AppKind::Silo => state.silo.list_ssh_keys().await?,
        AppKind::Bank => state.bank.list_ssh_keys().await?,
        AppKind::Cast => state.cast.list_ssh_keys().await?,
        AppKind::Warp => state.warp.list_ssh_keys().await?,
        AppKind::Gate => state.gate.list_ssh_keys().await?,
        AppKind::Veco => state.veco.list_ssh_keys(&id).await?,
        AppKind::Info => Vec::new(),
    };
    Ok(Json(keys))
}

async fn add_ssh_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateSshKeyReq>,
) -> BffResult<Json<SshKeyItem>> {
    let id = require_mutation(&state, &headers, false)?;
    if !halo_core::format::validate_ssh_pubkey(&req.public_key) {
        return Err(BffError::bad_request("invalid OpenSSH public key"));
    }
    let item = match state.config.app {
        AppKind::Silo => state.silo.add_ssh_key(&req).await?,
        AppKind::Bank => state.bank.add_ssh_key(&req).await?,
        AppKind::Cast => state.cast.add_ssh_key(&req).await?,
        AppKind::Warp => state.warp.add_ssh_key(&req).await?,
        AppKind::Gate => state.gate.add_ssh_key(&req).await?,
        AppKind::Veco => state.veco.add_ssh_key(&id, &req).await?,
        AppKind::Info => return Err(BffError::bad_request("SSH keys not applicable to info")),
    };
    Ok(Json(item))
}

async fn delete_ssh_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    match state.config.app {
        AppKind::Silo => state.silo.delete_ssh_key(&key_id).await?,
        AppKind::Bank => state.bank.delete_ssh_key(&key_id).await?,
        AppKind::Cast => state.cast.delete_ssh_key(&key_id).await?,
        AppKind::Warp => state.warp.delete_ssh_key(&key_id).await?,
        AppKind::Gate => state.gate.delete_ssh_key(&key_id).await?,
        AppKind::Veco => state.veco.delete_ssh_key(&id, &key_id).await?,
        AppKind::Info => return Err(BffError::bad_request("SSH keys not applicable to info")),
    }
    Ok(Json(ActionResult {
        ok: true,
        message: "SSH key removed".to_owned(),
        redirect: None,
    }))
}

// --- info ---

async fn info_snapshot(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<StatusSnapshot>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.info.snapshot().await?))
}

async fn info_dump_action(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(action): Path<DumpAction>,
    Json(req): Json<DumpChangeRequest>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.info.apply_dump_action(action, req).await?))
}

// --- silo ---

async fn silo_overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<SiloOverview>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.silo.overview().await?))
}

async fn silo_bucket_config(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
) -> BffResult<Json<BucketConfig>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.silo.bucket_config(&bucket).await?))
}

async fn silo_create_bucket(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBucketReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.silo.create_bucket(&req).await?))
}

async fn silo_update_bucket(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Json(req): Json<UpdateBucketReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.silo.update_bucket(&bucket, &req).await?))
}

async fn silo_delete_bucket(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.silo.delete_bucket(&bucket).await?))
}

#[derive(Deserialize)]
struct ListObjectsQuery {
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    token: Option<String>,
}

async fn silo_list_objects(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Query(q): Query<ListObjectsQuery>,
) -> BffResult<Json<ObjectListResult>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(
        state
            .silo
            .list_objects(&bucket, &q.prefix, q.token.as_deref())
            .await?,
    ))
}

#[derive(Deserialize)]
struct KeyQuery {
    key: String,
}

async fn silo_object_stat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Query(q): Query<KeyQuery>,
) -> BffResult<Json<ObjectStat>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.silo.object_stat(&bucket, &q.key).await?))
}

async fn silo_upload_object(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    mut multipart: Multipart,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    let mut key = String::new();
    let mut content_type: Option<String> = None;
    let mut data: Option<Bytes> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| BffError::bad_request(format!("multipart error: {e}")))?
    {
        match field.name() {
            Some("key") => {
                key = field.text().await.unwrap_or_default();
            }
            Some("file") => {
                if key.is_empty()
                    && let Some(fname) = field.file_name()
                {
                    key = fname.to_owned();
                }
                content_type = field.content_type().map(str::to_owned);
                data = Some(
                    field
                        .bytes()
                        .await
                        .map_err(|e| BffError::bad_request(format!("upload read failed: {e}")))?,
                );
            }
            _ => {}
        }
    }
    let body = data.ok_or_else(|| BffError::bad_request("missing file field"))?;
    Ok(Json(
        state
            .silo
            .upload_object(&bucket, &key, content_type.as_deref(), body)
            .await?,
    ))
}

async fn silo_delete_objects(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Json(req): Json<BatchDeleteReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.silo.delete_objects(&bucket, &req).await?))
}

async fn silo_presign(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PresignReq>,
) -> BffResult<Json<ShareLink>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.silo.presign(&req).await?))
}

async fn silo_put_lifecycle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bucket): Path<String>,
    Json(req): Json<LifecyclePutReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.silo.put_lifecycle(&bucket, &req.rules).await?))
}

async fn silo_list_keys(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<S3KeySummary>>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.silo.list_keys().await?))
}

async fn silo_create_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateAccessKeyReq>,
) -> BffResult<Json<CreatedAccessKey>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.silo.create_key(&req).await?))
}

async fn silo_revoke_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.silo.revoke_key(&id).await?))
}

// --- bank ---

async fn bank_overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<BankOverview>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.bank.overview().await?))
}

#[derive(Deserialize)]
struct BankPathsQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default = "default_page")]
    page: usize,
}

const fn default_page() -> usize {
    1
}

async fn bank_paths(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(cache): Path<String>,
    Query(q): Query<BankPathsQuery>,
) -> BffResult<Json<PathListResult>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(
        state
            .bank
            .list_paths(&cache, q.state.as_deref(), q.q.as_deref(), q.page)
            .await?,
    ))
}

async fn bank_create_cache(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateCacheReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.bank.create_cache(&req).await?))
}

async fn bank_delete_cache(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(cache): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.bank.delete_cache(&cache).await?))
}

async fn bank_put_pin(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PutPinReq>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    Ok(Json(
        state
            .bank
            .put_pin(&req, id.user.as_deref().unwrap_or("unknown"))
            .await?,
    ))
}

async fn bank_delete_pin(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((cache, name)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.bank.delete_pin(&cache, &name).await?))
}

async fn bank_list_tokens(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<IssuedToken>>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.bank.list_tokens().await?))
}

async fn bank_create_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBankTokenReq>,
) -> BffResult<Json<CreatedBankToken>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.bank.create_token(&req).await?))
}

async fn bank_revoke_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.bank.revoke_token(&id).await?))
}

async fn bank_trigger_gc(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.bank.trigger_gc().await?))
}

// --- cast ---

async fn cast_overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<CastOverview>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.cast.overview().await?))
}

async fn cast_run_detail(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<RunDetail>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.cast.run_detail(&id).await?))
}

async fn cast_trigger_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<TriggerRunReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.cast.trigger_run(&req).await?))
}

async fn cast_cancel_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.cast.cancel_run(&id).await?))
}

async fn cast_restart_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.cast.restart_run(&id).await?))
}

async fn cast_restart_job(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.cast.restart_job(&id).await?))
}

async fn cast_retry_publication(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.cast.retry_publication(&id).await?))
}

async fn cast_job_log(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<String> {
    let _ = require_signed_in(&state, &headers)?;
    state.cast.job_log(&id).await
}

async fn cast_job_log_stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Response> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(state.cast.stream_log_sse("job", &id).await?.into_response())
}

async fn cast_run_log_stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Response> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(state.cast.stream_log_sse("run", &id).await?.into_response())
}

async fn cast_builders(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<BuildersState>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.cast.builders().await?))
}

async fn cast_save_builder(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<BuilderInput>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.cast.save_builder(&req).await?))
}

async fn cast_delete_builder(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.cast.delete_builder(&name).await?))
}

async fn cast_check_builder(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.cast.check_builder(&name).await?))
}

async fn cast_refresh_hostkey(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.cast.refresh_hostkey(&name).await?))
}

async fn cast_set_system(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(system): Path<String>,
    Json(req): Json<SetSystemReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.cast.set_system(&system, &req).await?))
}

#[derive(Deserialize)]
struct RepoOptQuery {
    #[serde(default)]
    repo: Option<String>,
}

async fn cast_list_secrets(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<RepoOptQuery>,
) -> BffResult<Json<Vec<SecretStatus>>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.cast.list_secrets(q.repo.as_deref()).await?))
}

async fn cast_put_secret(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PutSecretReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.cast.put_secret(&req).await?))
}

async fn cast_delete_secret(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<RepoOptQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(
        state.cast.delete_secret(&name, q.repo.as_deref()).await?,
    ))
}

// --- warp ---

async fn warp_snapshot(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<WarpSnapshot>> {
    let id = require_signed_in(&state, &headers)?;
    if !id.is_admin_for(AppKind::Warp) {
        return Err(BffError::forbidden("warp administrator access required"));
    }
    Ok(Json(state.warp.snapshot().await?))
}

async fn warp_kill_ssh(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<KillSshReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.kill_ssh(&req).await?))
}

async fn warp_ssh_recording(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> BffResult<Json<SshRecording>> {
    let caller = require_signed_in(&state, &headers)?;
    if !caller.is_admin_for(AppKind::Warp) {
        return Err(BffError::forbidden("warp administrator access required"));
    }
    Ok(Json(state.warp.ssh_recording(&id).await?))
}

async fn warp_stop_tunnel(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<StopTunnelReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.stop_tunnel(&req).await?))
}

async fn warp_stop_serve(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<StopServeReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.stop_serve(&req).await?))
}

async fn warp_accept_transfer(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<TransferActionReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.accept_transfer(&req).await?))
}

async fn warp_reject_transfer(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<TransferActionReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.reject_transfer(&req).await?))
}

async fn warp_recheck_posture(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PostureRecheckReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.recheck_posture(&req).await?))
}

async fn warp_mint_enroll_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<MintEnrollTokenReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.mint_enroll_token(&req).await?))
}

async fn warp_mint_service_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<MintServiceTokenReq>,
) -> BffResult<Json<MintedWarpToken>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.mint_service_token(&req).await?))
}

async fn warp_verify_audit(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<AuditVerifyResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.warp.verify_audit().await?))
}

// --- gate ---

async fn gate_snapshot(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<GateSnapshot>> {
    let _ = require_signed_in(&state, &headers)?;
    Ok(Json(state.gate.snapshot().await?))
}

async fn gate_create_person(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreatePersonReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.gate.create_person(&req).await?))
}

async fn gate_update_person(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<UpdatePersonReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.gate.update_person(&name, &req).await?))
}

async fn gate_create_group(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateGroupReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.gate.create_group(&req).await?))
}

async fn gate_create_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateGateTokenReq>,
) -> BffResult<Json<CreatedGateToken>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.gate.create_token(&req).await?))
}

async fn gate_revoke_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(jti): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.gate.revoke_token(&jti).await?))
}

async fn gate_revoke_all_my_tokens(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, false)?;
    Ok(Json(state.gate.revoke_all_my_tokens().await?))
}

async fn gate_upsert_policy(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<UpsertPolicyReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.gate.upsert_policy(&req).await?))
}

async fn gate_delete_policy(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(group): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.gate.delete_policy(&group).await?))
}

async fn gate_add_redirect_url(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(client): Path<String>,
    Json(req): Json<AddRedirectUrlReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_mutation(&state, &headers, true)?;
    Ok(Json(state.gate.add_redirect_url(&client, &req).await?))
}

// --- veco ---

async fn veco_overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<VecoOverview>> {
    let id = caller_identity(&state, &headers);
    Ok(Json(state.veco.overview(&id).await?))
}

async fn veco_create_repo(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateRepoReq>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    Ok(Json(state.veco.create_repo(&id, &req).await?))
}

async fn veco_repo_summary(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<GitRepoSummary>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.repo_summary(&id, &repo).await?))
}

#[derive(Deserialize)]
struct RefPathQuery {
    #[serde(rename = "ref", default)]
    git_ref: Option<String>,
    #[serde(default)]
    path: String,
}

async fn veco_tree(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<RepoTreeView>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .veco
            .tree(&id, &repo, q.git_ref.as_deref(), &q.path)
            .await?,
    ))
}

async fn veco_blob(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<RepoBlobView>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .veco
            .blob(&id, &repo, q.git_ref.as_deref(), &q.path)
            .await?,
    ))
}

async fn veco_commits(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<Vec<GitCommitItem>>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state.veco.commits(&id, &repo, q.git_ref.as_deref()).await?,
    ))
}

async fn veco_commit_detail(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((repo, sha)): Path<(String, String)>,
) -> BffResult<Json<GitCommitItem>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.commit_detail(&id, &repo, &sha).await?))
}

async fn veco_blame(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Query(q): Query<RefPathQuery>,
) -> BffResult<Json<Vec<BlameLine>>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(
        state
            .veco
            .blame(&id, &repo, q.git_ref.as_deref(), &q.path)
            .await?,
    ))
}

async fn veco_issues(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<GitIssue>>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.issues(&id, &repo).await?))
}

async fn veco_create_issue(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateIssueReq>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.create_issue(&id, &repo, &req).await?))
}

async fn veco_patches(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<GitPatch>>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.patches(&id, &repo).await?))
}

async fn veco_create_patch(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreatePatchReq>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.create_patch(&id, &repo, &req).await?))
}

async fn veco_releases(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<GitRelease>>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.releases(&id, &repo).await?))
}

async fn veco_create_release(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<CreateReleaseReq>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.create_release(&id, &repo, &req).await?))
}

async fn veco_upload_release_asset(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((repo, tag)): Path<(String, String)>,
    mut multipart: Multipart,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    let repo = decode_percent(&repo);
    let mut name = String::new();
    let mut bytes: Option<Bytes> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| BffError::bad_request(format!("multipart error: {e}")))?
    {
        if field.name() == Some("file") {
            name = field.file_name().unwrap_or("asset.bin").to_owned();
            bytes = Some(
                field
                    .bytes()
                    .await
                    .map_err(|e| BffError::bad_request(format!("asset read failed: {e}")))?,
            );
        }
    }
    let payload = bytes.ok_or_else(|| BffError::bad_request("missing file field"))?;
    Ok(Json(
        state
            .veco
            .upload_release_asset(&id, &repo, &tag, &name, payload)
            .await?,
    ))
}

async fn veco_wiki(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<WikiPage>>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.wiki(&id, &repo).await?))
}

async fn veco_save_wiki(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
    Json(req): Json<SaveWikiReq>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.save_wiki(&id, &repo, &req).await?))
}

async fn veco_mirrors(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<Vec<MirrorLink>>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.mirrors(&id, &repo).await?))
}

async fn veco_radicle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<RadicleRepoState>> {
    let id = caller_identity(&state, &headers);
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.radicle(&id, &repo).await?))
}

async fn veco_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> BffResult<Json<RepoSettingsView>> {
    let id = require_signed_in(&state, &headers)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.settings(&id, &repo).await?))
}

async fn veco_replay_webhook(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((repo, hook_id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    let repo = decode_percent(&repo);
    Ok(Json(state.veco.replay_webhook(&id, &repo, &hook_id).await?))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn veco_search(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> BffResult<Json<Vec<SearchHit>>> {
    let id = caller_identity(&state, &headers);
    Ok(Json(state.veco.search(&id, &q.q).await?))
}

async fn veco_restore_trash(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(trash_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, false)?;
    Ok(Json(state.veco.restore_trash(&id, &trash_id).await?))
}

async fn veco_purge_trash(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(trash_id): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = require_mutation(&state, &headers, true)?;
    Ok(Json(state.veco.purge_trash(&id, &trash_id).await?))
}

async fn veco_acl_audit(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<AclAuditEntry>>> {
    let id = require_signed_in(&state, &headers)?;
    Ok(Json(state.veco.acl_audit(&id).await?))
}

async fn veco_doctor(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> BffResult<Json<DoctorReport>> {
    let id = require_signed_in(&state, &headers)?;
    Ok(Json(state.veco.doctor(&id).await?))
}

async fn veco_create_pat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreatePatReq>,
) -> BffResult<Json<CreatedPat>> {
    let id = require_mutation(&state, &headers, false)?;
    Ok(Json(state.veco.create_pat(&id, &req).await?))
}

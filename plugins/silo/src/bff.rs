//! BFF plugin, control client, and native SigV4 S3 client with STS presigning for `silo`.

use crate::protocol::{
    BatchDeleteReq, BucketConfig, BucketEncryptionPutReq, BucketPolicyPutReq, BucketSummary,
    BucketTagsPutReq, ClusterInfo, CopyObjectReq, CorsPutReq, CorsRule, CreateAccessKeyReq,
    CreateBucketReq, CreateFolderReq, CreatedAccessKey, DiskInfo, IdpProvider, LifecyclePutReq,
    LifecycleRule, MintedStsCredentials, MultipartPartItem, MultipartUploadItem, ObjectEntry,
    ObjectListResult, ObjectMetadataReq, ObjectStat, ObjectTagsReq, PresignReq, S3KeySummary,
    ServerNodeInfo, ShareLink, SiloAccess, SiloClusterStatus, SiloMetrics, SiloOverview,
    SiloPrefixPermissions, StsCredentialsReq, UpdateBucketReq,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Multipart, Path as AxumPath, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
    routing::{delete, get, post, put},
};
use bytes::Bytes;
use chrono::Utc;
use halo_core::format::{epoch_to_iso, validate_bucket, validate_s3_key, validate_s3_prefix};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    check_readyz, env_cred_or_path, env_str, fetch_readyz, proxy_add_ssh_key_body,
    proxy_delete_ssh_key, proxy_list_ssh_keys_with_query, send_json_with_token,
    send_text_with_token, unix_now,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem, routes::encode_segment,
};
use hmac::{Hmac, KeyInit, Mac};
use quick_xml::{
    Reader, Writer,
    events::{BytesEnd, BytesStart, BytesText, Event},
};
use reqwest::Method;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, Semaphore};
use tokio::task::JoinSet;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

const VERSION_TOKEN_SEP: char = '\u{1f}';
const MAX_OVERVIEW_CONCURRENCY: usize = 8;
const STS_MIN_TTL_SECS: u64 = 60;
const STS_MAX_TTL_SECS: u64 = 43_200;

#[derive(Debug, Clone)]
pub struct SiloPluginConfig {
    pub control_url: String,
    pub s3_url: String,
    pub public_s3_url: Option<String>,
    pub region: String,
    pub token_file: Option<PathBuf>,
}

impl Default for SiloPluginConfig {
    fn default() -> Self {
        Self {
            control_url: "http://127.0.0.1:9001".to_owned(),
            s3_url: "http://127.0.0.1:9000".to_owned(),
            public_s3_url: None,
            region: "us-east-1".to_owned(),
            token_file: None,
        }
    }
}

impl SiloPluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = env_str("SILO_CONTROL_URL") {
            cfg.control_url = v;
        }
        if let Some(v) = env_str("SILO_S3_URL") {
            cfg.s3_url = v;
        }
        cfg.public_s3_url = env_str("SILO_PUBLIC_S3_URL").or_else(|| env_str("STORAGE_ORIGIN"));
        if let Some(v) = env_str("SILO_REGION") {
            cfg.region = v;
        }
        cfg.token_file = env_cred_or_path("SILO_TOKEN_FILE", "silo-token");
        cfg
    }
}

pub struct SiloPlugin {
    config: SiloPluginConfig,
    http: reqwest::Client,
    no_token: TokenFileLoader,
}

impl SiloPlugin {
    pub fn new(config: SiloPluginConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            config,
            http,
            no_token: TokenFileLoader::new(None),
        }
    }

    pub fn from_env() -> Self {
        Self::new(SiloPluginConfig::from_env())
    }

    pub fn config(&self) -> &SiloPluginConfig {
        &self.config
    }

    pub fn backend(&self, http: reqwest::Client, cache: BffCache) -> SiloBackend {
        SiloBackend::new(
            http,
            self.config.control_url.clone(),
            self.config.s3_url.clone(),
            self.config.public_s3_url.clone(),
            self.config.region.clone(),
            TokenFileLoader::new(self.config.token_file.clone()),
            cache,
        )
    }
}

struct SiloRouteState {
    host: Arc<BffHost>,
    backend: Arc<SiloBackend>,
}

fn ssh_proxy_headers(id: &Identity) -> BffResult<Vec<(&'static str, String)>> {
    let user = id
        .user
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BffError::unauthorized("signed-in username required"))?;
    let mut out = vec![("X-Forwarded-Preferred-Username", user.to_owned())];
    if !id.roles.is_empty() {
        let groups: Vec<&str> = id.roles.iter().map(String::as_str).collect();
        out.push(("X-Forwarded-Groups", groups.join(",")));
    }
    Ok(out)
}

impl HaloBffPlugin for SiloPlugin {
    fn id(&self) -> &'static str {
        "silo"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let backend = Arc::new(self.backend(host.http.clone(), host.cache.clone()));
        let state = Arc::new(SiloRouteState { host, backend });
        Ok(Router::new()
            .route("/bff/v1/silo/overview", get(silo_overview))
            .route("/bff/v1/silo/cluster", get(silo_cluster))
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
                "/bff/v1/silo/buckets/{bucket}/folder",
                post(silo_create_folder),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/object",
                get(silo_object_stat),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/object/tags",
                put(silo_set_object_tags),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/object/metadata",
                put(silo_update_object_metadata),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/object/copy",
                post(silo_copy_object),
            )
            .route("/bff/v1/silo/buckets/{bucket}/raw", get(silo_raw_object))
            .route(
                "/bff/v1/silo/buckets/{bucket}/download",
                get(silo_download_object),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/upload",
                post(silo_upload_object),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/uploads",
                get(silo_list_multipart_uploads).delete(silo_abort_multipart_upload),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/uploads/parts",
                get(silo_list_multipart_parts),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/lifecycle",
                put(silo_put_lifecycle),
            )
            .route("/bff/v1/silo/buckets/{bucket}/cors", put(silo_put_cors))
            .route("/bff/v1/silo/buckets/{bucket}/policy", put(silo_put_policy))
            .route(
                "/bff/v1/silo/buckets/{bucket}/encryption",
                put(silo_put_encryption),
            )
            .route(
                "/bff/v1/silo/buckets/{bucket}/tags",
                put(silo_put_bucket_tags),
            )
            .route("/bff/v1/silo/presign", post(silo_presign))
            .route("/bff/v1/silo/sts-credentials", post(silo_mint_sts))
            .route(
                "/bff/v1/silo/keys",
                get(silo_list_keys).post(silo_create_key),
            )
            .route("/bff/v1/silo/keys/{id}", delete(silo_revoke_key))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        Box::pin(async move {
            let url = format!("{}/readyz", self.config.control_url.trim_end_matches('/'));
            let status = check_readyz(&self.http, &url).await;
            ("silo".to_owned(), status)
        })
    }

    fn list_ssh_keys(&self, id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(async move {
            let hdrs_owned = ssh_proxy_headers(&id)?;
            let hdrs: Vec<(&str, &str)> =
                hdrs_owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let query = id.is_admin_for("silo").then_some("all=true");
            proxy_list_ssh_keys_with_query(
                &self.http,
                &self.no_token,
                &self.config.control_url,
                query,
                &hdrs,
            )
            .await
        }))
    }

    fn add_ssh_key(
        &self,
        id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            let hdrs_owned = ssh_proxy_headers(&id)?;
            let hdrs: Vec<(&str, &str)> =
                hdrs_owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let name = req.title.trim();
            let pubkey = req.public_key.trim();
            let body = serde_json::json!({
                "name": name,
                "public_key": pubkey,
            });
            proxy_add_ssh_key_body(
                &self.http,
                &self.no_token,
                &self.config.control_url,
                name,
                pubkey,
                &body,
                &hdrs,
            )
            .await
        }))
    }

    fn delete_ssh_key(
        &self,
        id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        Some(Box::pin(async move {
            let hdrs_owned = ssh_proxy_headers(&id)?;
            let hdrs: Vec<(&str, &str)> =
                hdrs_owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
            proxy_delete_ssh_key(
                &self.http,
                &self.no_token,
                &self.config.control_url,
                &key_id,
                &hdrs,
            )
            .await?;
            Ok(ActionResult {
                ok: true,
                message: "SSH key removed".to_owned(),
                redirect: None,
            })
        }))
    }
}

fn require_silo_read(host: &BffHost, headers: &HeaderMap) -> BffResult<Identity> {
    let id = host.require_signed_in(headers)?;
    if !id.can_read_silo() {
        return Err(BffError::forbidden(
            "storage access requires a signed-in storage role",
        ));
    }
    Ok(id)
}

fn require_silo_write_mutation(host: &BffHost, headers: &HeaderMap) -> BffResult<Identity> {
    let id = host.require_mutation(headers)?;
    if !id.can_write_silo() {
        return Err(BffError::forbidden(
            "readwrite or admin permission required",
        ));
    }
    Ok(id)
}

async fn silo_overview(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<SiloOverview>> {
    let _ = require_silo_read(&state.host, &headers)?;
    Ok(Json(state.backend.overview().await?))
}

async fn silo_cluster(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ClusterInfo>> {
    let _ = state.host.require_admin(&headers, "silo")?;
    Ok(Json(state.backend.cluster_info().await?))
}

async fn silo_bucket_config(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
) -> BffResult<Json<BucketConfig>> {
    let _ = state.host.require_admin(&headers, "silo")?;
    Ok(Json(state.backend.bucket_config(&bucket).await?))
}

async fn silo_create_bucket(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBucketReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.create_bucket(&req).await?))
}

async fn silo_update_bucket(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<UpdateBucketReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.update_bucket(&bucket, &req).await?))
}

#[derive(Deserialize, Default)]
struct DeleteBucketQuery {
    #[serde(default)]
    force: Option<String>,
}

async fn silo_delete_bucket(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<DeleteBucketQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    let force = q
        .force
        .as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true") || v == "on");
    Ok(Json(state.backend.delete_bucket(&bucket, force).await?))
}

#[derive(Deserialize)]
struct ListObjectsQuery {
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    versions: Option<String>,
    #[serde(default)]
    recursive: Option<String>,
}

async fn silo_list_objects(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<ListObjectsQuery>,
) -> BffResult<Json<ObjectListResult>> {
    let _ = require_silo_read(&state.host, &headers)?;
    let versions = q
        .versions
        .as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let recursive = q
        .recursive
        .as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    Ok(Json(
        state
            .backend
            .list_objects(&bucket, &q.prefix, q.token.as_deref(), versions, recursive)
            .await?,
    ))
}

#[derive(Deserialize)]
struct KeyQuery {
    key: String,
    #[serde(default)]
    version_id: Option<String>,
}

async fn silo_object_stat(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<KeyQuery>,
) -> BffResult<Json<ObjectStat>> {
    let _ = require_silo_read(&state.host, &headers)?;
    Ok(Json(
        state
            .backend
            .object_stat(&bucket, &q.key, q.version_id.as_deref())
            .await?,
    ))
}

async fn silo_set_object_tags(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<ObjectTagsReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_silo_write_mutation(&state.host, &headers)?;
    Ok(Json(state.backend.set_object_tags(&bucket, &req).await?))
}

async fn silo_update_object_metadata(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<ObjectMetadataReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_silo_write_mutation(&state.host, &headers)?;
    Ok(Json(
        state.backend.update_object_metadata(&bucket, &req).await?,
    ))
}

async fn silo_copy_object(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<CopyObjectReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_silo_write_mutation(&state.host, &headers)?;
    Ok(Json(state.backend.copy_object(&bucket, &req).await?))
}

async fn silo_raw_object(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<KeyQuery>,
) -> BffResult<Response> {
    let _ = require_silo_read(&state.host, &headers)?;
    let range = extract_range_header(&headers);
    serve_object_stream(
        &state.backend,
        &bucket,
        &q.key,
        q.version_id.as_deref(),
        range.as_deref(),
        true,
    )
    .await
}

async fn silo_download_object(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<KeyQuery>,
) -> BffResult<Response> {
    let _ = require_silo_read(&state.host, &headers)?;
    let range = extract_range_header(&headers);
    serve_object_stream(
        &state.backend,
        &bucket,
        &q.key,
        q.version_id.as_deref(),
        range.as_deref(),
        false,
    )
    .await
}

fn extract_range_header(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::RANGE)?.to_str().ok()?.trim();
    if raw.len() <= 128
        && raw.starts_with("bytes=")
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'=' || b == b'-' || b == b',' || b == b' ')
    {
        Some(raw.to_owned())
    } else {
        None
    }
}

async fn serve_object_stream(
    backend: &SiloBackend,
    bucket: &str,
    key: &str,
    version_id: Option<&str>,
    range: Option<&str>,
    inline: bool,
) -> BffResult<Response> {
    let upstream = backend
        .stream_object(bucket, key, version_id, range)
        .await?;
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let s3_headers = upstream.headers().clone();
    let filename = sanitize_disposition_filename(key);
    let content_type = if inline {
        infer_raw_content_type(
            key,
            s3_headers.get("content-type").and_then(|v| v.to_str().ok()),
        )
    } else {
        "application/octet-stream"
    };
    let disp = format!(
        "{}; filename=\"{}\"",
        if inline { "inline" } else { "attachment" },
        filename
    );

    let body = Body::from_stream(upstream.bytes_stream());
    let mut resp = Response::new(body);
    *resp.status_mut() = status;
    let hdrs = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(content_type) {
        hdrs.insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&disp) {
        hdrs.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Some(cr) = s3_headers.get("content-range")
        && let Ok(v) = HeaderValue::from_bytes(cr.as_bytes())
    {
        hdrs.insert(header::CONTENT_RANGE, v);
    }
    if let Some(cl) = s3_headers.get("content-length")
        && let Ok(v) = HeaderValue::from_bytes(cl.as_bytes())
    {
        hdrs.insert(header::CONTENT_LENGTH, v);
    }
    if let Some(et) = s3_headers.get("etag")
        && let Ok(v) = HeaderValue::from_bytes(et.as_bytes())
    {
        hdrs.insert(header::ETAG, v);
    }
    hdrs.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    hdrs.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "sandbox; default-src 'none'; img-src 'self'; media-src 'self'; object-src 'self'",
        ),
    );
    hdrs.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

async fn silo_upload_object(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    mut multipart: Multipart,
) -> BffResult<Json<ActionResult>> {
    let _ = require_silo_write_mutation(&state.host, &headers)?;
    let mut prefix = String::new();
    let mut key = String::new();
    let mut file_name = String::new();
    let mut explicit_content_type: Option<String> = None;
    let mut file_content_type: Option<String> = None;
    let mut cache_control: Option<String> = None;
    let mut data: Option<Bytes> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| BffError::bad_request(format!("multipart error: {e}")))?
    {
        match field.name() {
            Some("prefix") => {
                prefix = field.text().await.unwrap_or_default().trim().to_owned();
            }
            Some("key") => {
                key = field.text().await.unwrap_or_default().trim().to_owned();
            }
            Some("content_type") => {
                let ct = field.text().await.unwrap_or_default().trim().to_owned();
                if !ct.is_empty() {
                    explicit_content_type = Some(ct);
                }
            }
            Some("cache_control") => {
                let cc = field.text().await.unwrap_or_default().trim().to_owned();
                if !cc.is_empty() {
                    cache_control = Some(cc);
                }
            }
            Some("file") => {
                if let Some(fname) = field.file_name() {
                    file_name = fname.to_owned();
                }
                file_content_type = field.content_type().map(str::to_owned);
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
    let final_key = if !prefix.is_empty() {
        let norm_prefix = if prefix.ends_with('/') {
            prefix
        } else {
            format!("{prefix}/")
        };
        let raw_name = if !key.is_empty() { key } else { file_name };
        if raw_name.starts_with(&norm_prefix) {
            raw_name
        } else {
            format!("{norm_prefix}{raw_name}")
        }
    } else if !key.is_empty() {
        key
    } else {
        file_name
    };
    let content_type = explicit_content_type.or(file_content_type);
    Ok(Json(
        state
            .backend
            .upload_object(
                &bucket,
                &final_key,
                content_type.as_deref(),
                cache_control.as_deref(),
                body,
            )
            .await?,
    ))
}

async fn silo_create_folder(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<CreateFolderReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_silo_write_mutation(&state.host, &headers)?;
    Ok(Json(state.backend.create_folder(&bucket, &req).await?))
}

async fn silo_delete_objects(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<BatchDeleteReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_silo_write_mutation(&state.host, &headers)?;
    Ok(Json(state.backend.delete_objects(&bucket, &req).await?))
}

#[derive(Deserialize)]
struct UploadIdQuery {
    key: String,
    upload_id: String,
}

async fn silo_list_multipart_uploads(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
) -> BffResult<Json<Vec<MultipartUploadItem>>> {
    let _ = require_silo_read(&state.host, &headers)?;
    Ok(Json(state.backend.list_multipart_uploads(&bucket).await?))
}

async fn silo_list_multipart_parts(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<UploadIdQuery>,
) -> BffResult<Json<Vec<MultipartPartItem>>> {
    let _ = require_silo_read(&state.host, &headers)?;
    Ok(Json(
        state
            .backend
            .list_multipart_parts(&bucket, &q.key, &q.upload_id)
            .await?,
    ))
}

async fn silo_abort_multipart_upload(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<UploadIdQuery>,
) -> BffResult<Json<ActionResult>> {
    let _ = require_silo_write_mutation(&state.host, &headers)?;
    Ok(Json(
        state
            .backend
            .abort_multipart_upload(&bucket, &q.key, &q.upload_id)
            .await?,
    ))
}

async fn silo_presign(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PresignReq>,
) -> BffResult<Json<ShareLink>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.presign(&req).await?))
}

async fn silo_mint_sts(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<StsCredentialsReq>,
) -> BffResult<Json<MintedStsCredentials>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.mint_sts_credentials(&req).await?))
}

async fn silo_put_lifecycle(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<LifecyclePutReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(
        state.backend.put_lifecycle(&bucket, &req.rules).await?,
    ))
}

async fn silo_put_cors(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<CorsPutReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.put_cors(&bucket, &req.rules).await?))
}

async fn silo_put_policy(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<BucketPolicyPutReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(
        state
            .backend
            .put_bucket_policy(&bucket, req.policy.as_deref())
            .await?,
    ))
}

async fn silo_put_encryption(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<BucketEncryptionPutReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(
        state
            .backend
            .put_bucket_encryption(&bucket, req.enabled)
            .await?,
    ))
}

async fn silo_put_bucket_tags(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<BucketTagsPutReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(
        state.backend.put_bucket_tags(&bucket, &req.tags).await?,
    ))
}

async fn silo_list_keys(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<S3KeySummary>>> {
    let _ = state.host.require_admin(&headers, "silo")?;
    Ok(Json(state.backend.list_keys().await?))
}

async fn silo_create_key(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateAccessKeyReq>,
) -> BffResult<Json<CreatedAccessKey>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.create_key(&req).await?))
}

async fn silo_revoke_key(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.revoke_key(&id).await?))
}

#[derive(Clone)]
struct EphemeralCreds {
    access_key_id: String,
    secret_access_key: String,
    session_token: String,
    expires_at: i64,
    region: Option<String>,
}

pub struct SiloBackend {
    http: reqwest::Client,
    control_url: String,
    s3_url: String,
    public_s3_url: String,
    region: String,
    idp_endpoint: String,
    token: Arc<TokenFileLoader>,
    creds: Arc<RwLock<Option<EphemeralCreds>>>,
    cache: BffCache,
}

impl Clone for SiloBackend {
    fn clone(&self) -> Self {
        Self {
            http: self.http.clone(),
            control_url: self.control_url.clone(),
            s3_url: self.s3_url.clone(),
            public_s3_url: self.public_s3_url.clone(),
            region: self.region.clone(),
            idp_endpoint: self.idp_endpoint.clone(),
            token: Arc::clone(&self.token),
            creds: Arc::clone(&self.creds),
            cache: self.cache.clone(),
        }
    }
}

impl SiloBackend {
    pub fn new(
        http: reqwest::Client,
        control_url: String,
        s3_url: String,
        public_s3_url: Option<String>,
        region: String,
        token: TokenFileLoader,
        cache: BffCache,
    ) -> Self {
        let public = public_s3_url.unwrap_or_else(|| s3_url.clone());
        let idp_endpoint = env_str("SILO_IDP_ENDPOINT")
            .unwrap_or_else(|| "https://gate.bresilla.com/oauth2/openid/silo".to_owned());
        Self {
            http,
            control_url: control_url.trim_end_matches('/').to_owned(),
            s3_url: s3_url.trim_end_matches('/').to_owned(),
            public_s3_url: public.trim_end_matches('/').to_owned(),
            region,
            idp_endpoint,
            token: Arc::new(token),
            creds: Arc::new(RwLock::new(None)),
            cache,
        }
    }

    async fn mint_s3_creds(
        &self,
        ttl_seconds: Option<u64>,
        access: Option<&SiloAccess>,
    ) -> BffResult<EphemeralCreds> {
        #[derive(Deserialize)]
        struct CredReply {
            access_key_id: String,
            secret_access_key: String,
            #[serde(default)]
            session_token: String,
            expires_at: i64,
            #[serde(default)]
            region: Option<String>,
        }
        let url = format!("{}/api/v1/auth/s3-credentials", self.control_url);
        let mut map = serde_json::Map::new();
        if let Some(ttl) = ttl_seconds {
            map.insert("ttl_seconds".to_owned(), serde_json::Value::from(ttl));
        }
        if let Some(acc) = access
            && !acc.is_empty()
        {
            map.insert(
                "access".to_owned(),
                serde_json::to_value(acc).map_err(|e| BffError::bad_request(e.to_string()))?,
            );
        }
        let payload = serde_json::Value::Object(map);
        let reply: CredReply = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&payload),
            &[],
        )
        .await?;
        Ok(EphemeralCreds {
            access_key_id: reply.access_key_id,
            secret_access_key: reply.secret_access_key,
            session_token: reply.session_token,
            expires_at: reply.expires_at,
            region: reply.region,
        })
    }

    pub async fn mint_sts_credentials(
        &self,
        req: &StsCredentialsReq,
    ) -> BffResult<MintedStsCredentials> {
        let ttl = req
            .ttl_seconds
            .map(|t| t.clamp(STS_MIN_TTL_SECS, STS_MAX_TTL_SECS));
        let access = req.access.as_ref().filter(|a| !a.is_empty());
        let creds = self.mint_s3_creds(ttl, access).await?;
        Ok(MintedStsCredentials {
            access_key_id: creds.access_key_id,
            secret_access_key: creds.secret_access_key,
            session_token: creds.session_token,
            expires_at: creds.expires_at,
            region: creds.region.unwrap_or_else(|| self.region.clone()),
            endpoint: self.public_s3_url.clone(),
        })
    }

    /// Mints or returns cached ephemeral STS S3 credentials via `/api/v1/auth/s3-credentials`.
    async fn s3_creds(&self, force_refresh: bool) -> BffResult<EphemeralCreds> {
        let now = unix_now();
        if !force_refresh
            && let Some(c) = self.creds.read().await.as_ref()
            && c.expires_at > now + 30
        {
            return Ok(c.clone());
        }
        let creds = self.mint_s3_creds(None, None).await?;
        *self.creds.write().await = Some(creds.clone());
        Ok(creds)
    }

    async fn get_versioning(&self, bucket: &str) -> String {
        match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("versioning", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await
        {
            Ok((_, xml)) => parse_versioning_xml(&xml),
            Err(_) => "Disabled".to_owned(),
        }
    }

    async fn get_cors(&self, bucket: &str) -> Vec<CorsRule> {
        match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("cors", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await
        {
            Ok((_, xml)) => parse_cors_xml(&xml).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    async fn get_bucket_policy(&self, bucket: &str) -> Option<String> {
        match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("policy", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await
        {
            Ok((_, body)) => {
                let trimmed = body.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_owned())
                }
            }
            Err(_) => None,
        }
    }

    async fn get_policy_status(&self, bucket: &str) -> bool {
        match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("policyStatus", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await
        {
            Ok((_, xml)) => parse_policy_status_xml(&xml),
            Err(_) => false,
        }
    }

    async fn get_bucket_encryption(&self, bucket: &str) -> String {
        match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("encryption", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await
        {
            Ok((_, xml)) => parse_encryption_xml(&xml),
            Err(_) => "Not configured".to_owned(),
        }
    }

    async fn get_bucket_tags(&self, bucket: &str) -> BTreeMap<String, String> {
        match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("tagging", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await
        {
            Ok((_, xml)) => parse_tags_xml(&xml).unwrap_or_default(),
            Err(_) => BTreeMap::new(),
        }
    }

    async fn get_lifecycle(&self, bucket: &str) -> Vec<LifecycleRule> {
        match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("lifecycle", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await
        {
            Ok((_, body)) => parse_lifecycle_xml(&body).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    async fn fetch_metrics(&self) -> Option<SiloMetrics> {
        let url = format!("{}/metrics", self.control_url);
        let text = send_text_with_token(&self.http, &self.token, Method::GET, &url, None, &[])
            .await
            .ok()?;
        parse_prometheus_metrics(&text)
    }

    async fn count_bucket_objects(&self, bucket: &str) -> Option<(u64, u64)> {
        let mut count = 0u64;
        let mut bytes = 0u64;
        let mut token: Option<String> = None;
        for _ in 0..20 {
            let mut query: Vec<(&str, &str)> = vec![("list-type", "2"), ("max-keys", "1000")];
            if let Some(ref t) = token {
                query.push(("continuation-token", t.as_str()));
            }
            let Ok((_, xml)) = self
                .s3_request(
                    Method::GET,
                    &format!("/{bucket}"),
                    &query,
                    Bytes::new(),
                    None,
                    &[],
                )
                .await
            else {
                return if count > 0 || bytes > 0 {
                    Some((count, bytes))
                } else {
                    None
                };
            };
            let Ok(list) = parse_list_objects_xml(bucket, "", &xml) else {
                break;
            };
            for e in &list.entries {
                if !e.is_dir {
                    count = count.saturating_add(1);
                    bytes = bytes.saturating_add(e.size_bytes);
                }
            }
            if !list.is_truncated {
                break;
            }
            token = list.next_continuation_token;
            if token.is_none() {
                break;
            }
        }
        Some((count, bytes))
    }

    async fn fetch_bucket_summary(&self, b: serde_json::Value) -> Option<BucketSummary> {
        let name = b
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        if name.is_empty() {
            return None;
        }
        let detail_url = format!(
            "{}/api/v1/buckets/{}",
            self.control_url,
            encode_segment(&name)
        );
        let (detail_res, counts, versioning_s3) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &detail_url,
                None,
                &[],
            ),
            self.count_bucket_objects(&name),
            self.get_versioning(&name),
        );
        let detail = detail_res.unwrap_or_else(|_| b.clone());
        let versioning = if versioning_s3 != "Disabled" {
            versioning_s3
        } else {
            detail
                .get("versioning")
                .or_else(|| b.get("versioning"))
                .and_then(|v| v.as_str())
                .unwrap_or("Disabled")
                .to_owned()
        };
        let used = detail
            .get("used_bytes")
            .or_else(|| b.get("used_bytes"))
            .and_then(|v| v.as_u64())
            .or_else(|| counts.map(|(_, bytes)| bytes));
        let objects = counts
            .map(|(cnt, _)| cnt)
            .or_else(|| detail.get("objects").and_then(|v| v.as_u64()))
            .or_else(|| b.get("objects").and_then(|v| v.as_u64()));
        let public_read = detail
            .get("public_read")
            .or_else(|| b.get("public_read"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let anonymous = if public_read { "download" } else { "none" }.to_owned();

        Some(BucketSummary {
            name,
            owner_sub: detail
                .get("owner_sub")
                .or_else(|| b.get("owner_sub"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            created_at: detail
                .get("created_at")
                .or_else(|| b.get("created_at"))
                .and_then(parse_timestamp_opt),
            objects,
            size_bytes: used,
            public_read,
            anonymous: Some(anonymous),
            versioning: Some(versioning),
            quota_bytes: detail
                .get("quota_bytes")
                .or_else(|| b.get("quota_bytes"))
                .and_then(|v| v.as_u64()),
        })
    }

    pub async fn overview(&self) -> BffResult<SiloOverview> {
        const KEY: &str = "silo:overview";
        if let Some(ov) = self.cache.get_json::<SiloOverview>(KEY).await {
            return Ok(ov);
        }
        let url = format!("{}/api/v1/buckets", self.control_url);
        let (val_res, readyz) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &url,
                None,
                &[],
            ),
            fetch_readyz(&self.http, &self.control_url, "silo"),
        );
        let val = val_res?;
        let arr = val
            .get("buckets")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        // Prime cached STS creds once before fanning out concurrent S3 calls.
        if !arr.is_empty() {
            let _ = self.s3_creds(false).await;
        }

        let sem = Arc::new(Semaphore::new(MAX_OVERVIEW_CONCURRENCY));
        let mut join_set = JoinSet::new();
        for b in arr {
            let backend = self.clone();
            let permit = Arc::clone(&sem);
            join_set.spawn(async move {
                let _guard = permit.acquire_owned().await.ok()?;
                backend.fetch_bucket_summary(b).await
            });
        }

        let mut total_used = 0u64;
        let mut buckets = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok(Some(summary)) = res {
                if let Some(u) = summary.size_bytes {
                    total_used = total_used.saturating_add(u);
                }
                buckets.push(summary);
            }
        }
        buckets.sort_by(|a, b| a.name.cmp(&b.name));
        let ov = SiloOverview {
            cluster: SiloClusterStatus {
                readyz,
                bucket_count: buckets.len(),
                total_used_bytes: total_used,
            },
            buckets,
            public_s3_url: self.public_s3_url.clone(),
        };
        self.cache.put_json(KEY, &ov).await;
        Ok(ov)
    }

    pub async fn cluster_info(&self) -> BffResult<ClusterInfo> {
        let start = Instant::now();
        let (readyz, metrics, ov_res) = tokio::join!(
            fetch_readyz(&self.http, &self.control_url, "silo"),
            self.fetch_metrics(),
            self.overview(),
        );
        let latency_ms = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        let ready = matches!(
            readyz.status.as_str(),
            "ready" | "ok" | "online" | "healthy"
        );

        let ov = ov_res.unwrap_or_default();
        let used_bytes: u64 = ov.buckets.iter().filter_map(|b| b.size_bytes).sum();
        let objects: u64 = ov.buckets.iter().filter_map(|b| b.objects).sum();
        let endpoint = Url::parse(&self.s3_url)
            .ok()
            .and_then(|u| {
                u.host_str().map(|h| match u.port() {
                    Some(p) => format!("{h}:{p}"),
                    None => h.to_owned(),
                })
            })
            .unwrap_or_else(|| self.s3_url.clone());

        let version = if readyz.version.is_empty() {
            "silo".to_owned()
        } else {
            readyz.version.clone()
        };
        let total_bytes = readyz
            .checks
            .get("total_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let deployment_id = readyz
            .checks
            .get("deployment_id")
            .and_then(|v| v.as_str())
            .map(str::to_owned);

        Ok(ClusterInfo {
            mode: "fs".to_owned(),
            status: if ready { "online" } else { "degraded" }.to_owned(),
            deployment_id,
            version: Some(version.clone()),
            region: Some(self.region.clone()),
            latency_ms: Some(latency_ms),
            servers_online: u32::from(ready),
            servers_offline: u32::from(!ready),
            drives_online: u32::from(ready),
            drives_offline: u32::from(!ready),
            used_bytes,
            total_bytes,
            buckets: ov.buckets.len(),
            objects,
            servers: vec![ServerNodeInfo {
                endpoint: endpoint.clone(),
                state: if ready { "online" } else { "offline" }.to_owned(),
                uptime: "—".to_owned(),
                version,
                drives_online: u32::from(ready),
                drives_offline: u32::from(!ready),
            }],
            disks: vec![DiskInfo {
                endpoint,
                path: "/srv/s3".to_owned(),
                state: if ready { "ok" } else { "offline" }.to_owned(),
                used_bytes,
                total_bytes,
                healing: false,
            }],
            pools: Vec::new(),
            scanner: None,
            idp_providers: vec![IdpProvider {
                name: "gate".to_owned(),
                r#type: "openid".to_owned(),
                enabled: true,
                endpoint: self.idp_endpoint.clone(),
            }],
            metrics,
        })
    }

    pub async fn bucket_config(&self, bucket: &str) -> BffResult<BucketConfig> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        let url = format!(
            "{}/api/v1/buckets/{}",
            self.control_url,
            encode_segment(bucket)
        );
        let _ = self.s3_creds(false).await;
        let (
            val_res,
            versioning_s3,
            lifecycle_rules,
            cors_rules,
            policy,
            policy_is_public,
            encryption,
            tags,
            counts,
        ) = tokio::join!(
            send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &url,
                None,
                &[],
            ),
            self.get_versioning(bucket),
            self.get_lifecycle(bucket),
            self.get_cors(bucket),
            self.get_bucket_policy(bucket),
            self.get_policy_status(bucket),
            self.get_bucket_encryption(bucket),
            self.get_bucket_tags(bucket),
            self.count_bucket_objects(bucket),
        );
        let val = val_res?;
        let versioning = if versioning_s3 != "Disabled" {
            versioning_s3
        } else {
            val.get("versioning")
                .and_then(|v| v.as_str())
                .unwrap_or("Disabled")
                .to_owned()
        };
        let public_read = val
            .get("public_read")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let anonymous = if public_read { "download" } else { "none" }.to_owned();
        let used_bytes = val
            .get("used_bytes")
            .and_then(|v| v.as_u64())
            .or_else(|| counts.map(|(_, b)| b))
            .unwrap_or(0);
        let objects = counts
            .map(|(c, _)| c)
            .or_else(|| val.get("objects").and_then(|v| v.as_u64()))
            .unwrap_or(0);

        Ok(BucketConfig {
            name: bucket.to_owned(),
            versioning,
            public_read,
            anonymous,
            quota_bytes: val.get("quota_bytes").and_then(|v| v.as_u64()),
            used_bytes,
            objects,
            encryption,
            policy,
            policy_is_public,
            tags,
            lifecycle_rules,
            cors_rules,
        })
    }

    pub async fn create_bucket(&self, req: &CreateBucketReq) -> BffResult<ActionResult> {
        if !validate_bucket(&req.name) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        self.s3_request(
            Method::PUT,
            &format!("/{}", req.name),
            &[],
            Bytes::new(),
            None,
            &[],
        )
        .await?;
        if req.versioning {
            let xml = r#"<VersioningConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Status>Enabled</Status></VersioningConfiguration>"#;
            self.s3_request(
                Method::PUT,
                &format!("/{}", req.name),
                &[("versioning", "")],
                Bytes::from(xml),
                Some("application/xml"),
                &[],
            )
            .await?;
        }
        if req.public_read || req.quota_bytes.is_some() {
            let patch = UpdateBucketReq {
                public_read: Some(req.public_read),
                anonymous: None,
                quota_bytes: req.quota_bytes.map(Some),
                versioning: None,
            };
            let _ = self.update_bucket(&req.name, &patch).await;
        }
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("created bucket {}", req.name),
            redirect: None,
        })
    }

    pub async fn update_bucket(
        &self,
        bucket: &str,
        req: &UpdateBucketReq,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        let url = format!(
            "{}/api/v1/buckets/{}",
            self.control_url,
            encode_segment(bucket)
        );
        let mut body = serde_json::Map::new();
        if let Some(pr) = req.public_read {
            body.insert("public_read".to_owned(), serde_json::Value::Bool(pr));
        } else if let Some(ref policy) = req.anonymous {
            let pr =
                policy.eq_ignore_ascii_case("download") || policy.eq_ignore_ascii_case("public");
            body.insert("public_read".to_owned(), serde_json::Value::Bool(pr));
        }
        if let Some(q) = req.quota_bytes {
            body.insert(
                "quota_bytes".to_owned(),
                q.map(serde_json::Value::from)
                    .unwrap_or(serde_json::Value::Null),
            );
        }
        if !body.is_empty() {
            let _ = send_text_with_token(
                &self.http,
                &self.token,
                Method::PATCH,
                &url,
                Some(&serde_json::Value::Object(body)),
                &[],
            )
            .await?;
        }
        if let Some(ref ver) = req.versioning {
            let status = if ver.eq_ignore_ascii_case("enabled") {
                "Enabled"
            } else {
                "Suspended"
            };
            let xml = format!(
                r#"<VersioningConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Status>{status}</Status></VersioningConfiguration>"#
            );
            self.s3_request(
                Method::PUT,
                &format!("/{bucket}"),
                &[("versioning", "")],
                Bytes::from(xml),
                Some("application/xml"),
                &[],
            )
            .await?;
        }
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("bucket '{bucket}' updated"),
            redirect: None,
        })
    }

    pub async fn delete_bucket(&self, bucket: &str, force: bool) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        if force {
            self.empty_prefix(bucket, "").await?;
            self.empty_versions(bucket).await;
        }
        self.s3_request(
            Method::DELETE,
            &format!("/{bucket}"),
            &[],
            Bytes::new(),
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("removed bucket {bucket}"),
            redirect: None,
        })
    }

    async fn empty_versions(&self, bucket: &str) {
        let mut token: Option<String> = None;
        for _ in 0..50 {
            let Ok(list) = self
                .list_objects(bucket, "", token.as_deref(), true, false)
                .await
            else {
                break;
            };
            if list.entries.is_empty() {
                break;
            }
            for entry in &list.entries {
                if entry.is_dir {
                    continue;
                }
                let path = format!("/{bucket}/{}", encode_s3_key_path(&entry.key));
                let mut query: Vec<(&str, &str)> = Vec::new();
                if let Some(ref vid) = entry.version_id
                    && !vid.is_empty()
                {
                    query.push(("versionId", vid.as_str()));
                }
                let _ = self
                    .s3_request(Method::DELETE, &path, &query, Bytes::new(), None, &[])
                    .await;
            }
            if !list.is_truncated {
                break;
            }
            token = list.next_continuation_token;
            if token.is_none() {
                break;
            }
        }
    }

    async fn empty_prefix(&self, bucket: &str, prefix: &str) -> BffResult<usize> {
        let mut deleted = 0usize;
        let mut token: Option<String> = None;
        for _ in 0..50 {
            let mut query: Vec<(&str, &str)> = vec![("list-type", "2"), ("max-keys", "1000")];
            if !prefix.is_empty() {
                query.push(("prefix", prefix));
            }
            if let Some(ref t) = token {
                query.push(("continuation-token", t.as_str()));
            }
            let xml = match self
                .s3_request(
                    Method::GET,
                    &format!("/{bucket}"),
                    &query,
                    Bytes::new(),
                    None,
                    &[],
                )
                .await
            {
                Ok((_, xml)) => xml,
                Err(e) if e.0.status == 404 => break,
                Err(e) => return Err(e),
            };
            let list = parse_list_objects_xml(bucket, "", &xml)?;
            for entry in &list.entries {
                if !entry.is_dir {
                    let path = format!("/{bucket}/{}", encode_s3_key_path(&entry.key));
                    self.s3_request(Method::DELETE, &path, &[], Bytes::new(), None, &[])
                        .await?;
                    deleted += 1;
                }
            }
            if !list.is_truncated {
                break;
            }
            token = list.next_continuation_token;
            if token.is_none() {
                break;
            }
        }
        Ok(deleted)
    }

    pub async fn list_objects(
        &self,
        bucket: &str,
        prefix: &str,
        token: Option<&str>,
        versions: bool,
        recursive: bool,
    ) -> BffResult<ObjectListResult> {
        if !validate_bucket(bucket) || !validate_s3_prefix(prefix) {
            return Err(BffError::bad_request("invalid bucket or prefix"));
        }
        if versions {
            let mut query: Vec<(&str, &str)> = vec![("versions", ""), ("max-keys", "200")];
            if !prefix.is_empty() {
                query.push(("prefix", prefix));
            }
            let marker_parts: Option<(&str, Option<&str>)> =
                token
                    .filter(|s| !s.is_empty())
                    .map(|t| match t.split_once(VERSION_TOKEN_SEP) {
                        Some((km, vm)) if !vm.is_empty() => (km, Some(vm)),
                        Some((km, _)) => (km, None),
                        None => (t, None),
                    });
            if let Some((km, vm)) = marker_parts {
                query.push(("key-marker", km));
                if let Some(v) = vm {
                    query.push(("version-id-marker", v));
                }
            }
            let (_, body) = self
                .s3_request(
                    Method::GET,
                    &format!("/{bucket}"),
                    &query,
                    Bytes::new(),
                    None,
                    &[],
                )
                .await?;
            return parse_list_object_versions_xml(bucket, prefix, &body);
        }

        let mut query = vec![("list-type", "2"), ("max-keys", "200")];
        if !recursive {
            query.push(("delimiter", "/"));
        }
        if !prefix.is_empty() {
            query.push(("prefix", prefix));
        }
        if let Some(t) = token.filter(|s| !s.is_empty()) {
            query.push(("continuation-token", t));
        }
        let (_, body) = self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &query,
                Bytes::new(),
                None,
                &[],
            )
            .await?;
        let mut res = parse_list_objects_xml(bucket, prefix, &body)?;
        res.recursive = recursive;
        Ok(res)
    }

    pub async fn object_stat(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
    ) -> BffResult<ObjectStat> {
        if !validate_bucket(bucket) || !validate_s3_key(key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        let mut head_q: Vec<(&str, &str)> = Vec::new();
        let mut tag_q: Vec<(&str, &str)> = vec![("tagging", "")];
        if let Some(vid) = version_id.filter(|s| !s.is_empty()) {
            head_q.push(("versionId", vid));
            tag_q.push(("versionId", vid));
        }
        let (headers, _) = self
            .s3_request(Method::HEAD, &path, &head_q, Bytes::new(), None, &[])
            .await?;
        let size_bytes = headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let content_type = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let cache_control = headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let content_disposition = headers
            .get("content-disposition")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let content_encoding = headers
            .get("content-encoding")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let etag = headers
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_matches('"').to_owned());
        let last_modified = headers
            .get("last-modified")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let version_id_out = headers
            .get("x-amz-version-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .or_else(|| version_id.map(str::to_owned));
        let storage_class = headers
            .get("x-amz-storage-class")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut metadata = BTreeMap::new();
        for (k, v) in &headers {
            if let Some(mk) = k.as_str().strip_prefix("x-amz-meta-")
                && let Ok(val) = v.to_str()
            {
                metadata.insert(mk.to_owned(), val.to_owned());
            }
        }
        let tags = match self
            .s3_request(Method::GET, &path, &tag_q, Bytes::new(), None, &[])
            .await
        {
            Ok((_, xml)) => parse_tags_xml(&xml).unwrap_or_default(),
            Err(_) => BTreeMap::new(),
        };
        Ok(ObjectStat {
            bucket: bucket.to_owned(),
            key: key.to_owned(),
            size_bytes,
            content_type,
            cache_control,
            content_disposition,
            content_encoding,
            etag,
            last_modified,
            version_id: version_id_out,
            storage_class,
            metadata,
            tags,
        })
    }

    pub async fn stream_object(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
        range: Option<&str>,
    ) -> BffResult<reqwest::Response> {
        if !validate_bucket(bucket) || !validate_s3_key(key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        let mut query: Vec<(&str, &str)> = Vec::new();
        if let Some(vid) = version_id.filter(|s| !s.is_empty()) {
            query.push(("versionId", vid));
        }
        let mut extra: Vec<(&str, &str)> = Vec::new();
        if let Some(r) = range.filter(|s| !s.is_empty()) {
            extra.push(("range", r));
        }
        self.s3_request_stream(Method::GET, &path, &query, Bytes::new(), None, &extra)
            .await
    }

    pub async fn set_object_tags(
        &self,
        bucket: &str,
        req: &ObjectTagsReq,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) || !validate_s3_key(&req.key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        for (k, v) in &req.tags {
            if !is_valid_tag_key(k) || !is_valid_tag_value(v) {
                return Err(BffError::bad_request("invalid object tag key or value"));
            }
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(&req.key));
        let mut query: Vec<(&str, &str)> = vec![("tagging", "")];
        if let Some(ref vid) = req.version_id
            && !vid.is_empty()
        {
            query.push(("versionId", vid.as_str()));
        }
        if req.tags.is_empty() {
            match self
                .s3_request(Method::DELETE, &path, &query, Bytes::new(), None, &[])
                .await
            {
                Ok(_) => {}
                Err(e) if e.0.status == 404 => {}
                Err(e) => return Err(e),
            }
        } else {
            let xml = serialize_tags_xml(&req.tags)?;
            self.s3_request(
                Method::PUT,
                &path,
                &query,
                Bytes::from(xml),
                Some("application/xml"),
                &[],
            )
            .await?;
        }
        Ok(ActionResult {
            ok: true,
            message: "tags saved".to_owned(),
            redirect: None,
        })
    }

    pub async fn update_object_metadata(
        &self,
        bucket: &str,
        req: &ObjectMetadataReq,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) || !validate_s3_key(&req.key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let ct = req.content_type.trim();
        if ct.is_empty() || !is_safe_header_value(ct) {
            return Err(BffError::bad_request("invalid Content-Type"));
        }
        let mut copy_source = format!(
            "/{}/{}",
            encode_segment(bucket),
            encode_s3_key_path(&req.key)
        );
        if let Some(ref vid) = req.version_id
            && !vid.is_empty()
        {
            copy_source.push_str("?versionId=");
            copy_source.push_str(&encode_segment(vid));
        }

        let mut owned_headers: Vec<(String, String)> = vec![
            ("x-amz-copy-source".to_owned(), copy_source),
            ("x-amz-metadata-directive".to_owned(), "REPLACE".to_owned()),
        ];
        if let Some(cc) = req
            .cache_control
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !is_safe_header_value(cc) {
                return Err(BffError::bad_request("invalid Cache-Control"));
            }
            owned_headers.push(("cache-control".to_owned(), cc.to_owned()));
        }
        if let Some(cd) = req
            .content_disposition
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !is_safe_header_value(cd) {
                return Err(BffError::bad_request("invalid Content-Disposition"));
            }
            owned_headers.push(("content-disposition".to_owned(), cd.to_owned()));
        }
        if let Some(ce) = req
            .content_encoding
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !is_safe_header_value(ce) {
                return Err(BffError::bad_request("invalid Content-Encoding"));
            }
            owned_headers.push(("content-encoding".to_owned(), ce.to_owned()));
        }
        for (k, v) in &req.metadata {
            let kt = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kt.is_empty() {
                continue;
            }
            if !is_valid_meta_key(&kt) || !is_safe_header_value(vt) {
                return Err(BffError::bad_request(format!(
                    "invalid custom metadata entry: {kt}"
                )));
            }
            owned_headers.push((format!("x-amz-meta-{kt}"), vt.to_owned()));
        }

        let extra: Vec<(&str, &str)> = owned_headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let path = format!("/{bucket}/{}", encode_s3_key_path(&req.key));
        self.s3_request(Method::PUT, &path, &[], Bytes::new(), Some(ct), &extra)
            .await?;
        Ok(ActionResult {
            ok: true,
            message: "metadata updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn copy_object(&self, bucket: &str, req: &CopyObjectReq) -> BffResult<ActionResult> {
        let dst_bucket = req.dest_bucket.trim();
        let dst_key = req.dest_key.trim();
        if !validate_bucket(bucket)
            || !validate_s3_key(&req.key)
            || !validate_bucket(dst_bucket)
            || !validate_s3_key(dst_key)
        {
            return Err(BffError::bad_request("invalid source or destination"));
        }
        let mut copy_source = format!(
            "/{}/{}",
            encode_segment(bucket),
            encode_s3_key_path(&req.key)
        );
        if let Some(ref vid) = req.version_id
            && !vid.is_empty()
        {
            copy_source.push_str("?versionId=");
            copy_source.push_str(&encode_segment(vid));
        }
        let dst_path = format!("/{dst_bucket}/{}", encode_s3_key_path(dst_key));
        self.s3_request(
            Method::PUT,
            &dst_path,
            &[],
            Bytes::new(),
            None,
            &[("x-amz-copy-source", copy_source.as_str())],
        )
        .await?;
        if req.move_object && (bucket != dst_bucket || req.key != dst_key) {
            let src_path = format!("/{bucket}/{}", encode_s3_key_path(&req.key));
            self.s3_request(Method::DELETE, &src_path, &[], Bytes::new(), None, &[])
                .await?;
        }
        self.cache.invalidate("silo:overview").await;
        let is_restore = req.version_id.as_deref().is_some_and(|v| !v.is_empty())
            && bucket == dst_bucket
            && req.key == dst_key
            && !req.move_object;
        Ok(ActionResult {
            ok: true,
            message: if is_restore {
                format!("restored {dst_key}")
            } else if req.move_object {
                format!("moved to {dst_bucket}/{dst_key}")
            } else {
                format!("copied to {dst_bucket}/{dst_key}")
            },
            redirect: None,
        })
    }

    pub async fn upload_object(
        &self,
        bucket: &str,
        key: &str,
        content_type: Option<&str>,
        cache_control: Option<&str>,
        body: Bytes,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) || !validate_s3_key(key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let mut extra: Vec<(&str, &str)> = Vec::new();
        if let Some(cc) = cache_control.map(str::trim).filter(|s| !s.is_empty()) {
            if !is_safe_header_value(cc) {
                return Err(BffError::bad_request("invalid Cache-Control"));
            }
            extra.push(("cache-control", cc));
        }
        let ct = content_type.map(str::trim).filter(|s| !s.is_empty());
        if let Some(c) = ct
            && !is_safe_header_value(c)
        {
            return Err(BffError::bad_request("invalid Content-Type"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        self.s3_request(Method::PUT, &path, &[], body, ct, &extra)
            .await?;
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("uploaded {bucket}/{key}"),
            redirect: None,
        })
    }

    pub async fn create_folder(
        &self,
        bucket: &str,
        req: &CreateFolderReq,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) || !validate_s3_prefix(&req.prefix) {
            return Err(BffError::bad_request("invalid bucket or prefix"));
        }
        let folder = req.folder.trim().trim_matches('/');
        if folder.is_empty() {
            return Err(BffError::bad_request("folder name required"));
        }
        let norm_prefix = if req.prefix.is_empty() {
            String::new()
        } else if req.prefix.ends_with('/') {
            req.prefix.clone()
        } else {
            format!("{}/", req.prefix)
        };
        let key = format!("{norm_prefix}{folder}/.keep");
        if !validate_s3_key(&key) {
            return Err(BffError::bad_request("invalid folder name"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(&key));
        self.s3_request(Method::PUT, &path, &[], Bytes::new(), None, &[])
            .await?;
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("created folder {folder}/"),
            redirect: None,
        })
    }

    pub async fn delete_objects(
        &self,
        bucket: &str,
        req: &BatchDeleteReq,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) || req.keys.is_empty() {
            return Err(BffError::bad_request("invalid bucket or empty key list"));
        }
        for key in &req.keys {
            if !validate_s3_key(key) {
                return Err(BffError::bad_request(format!("invalid object key: {key}")));
            }
        }
        if req.recursive {
            let mut total = 0usize;
            for key in &req.keys {
                total += self.empty_prefix(bucket, key).await?;
            }
            self.cache.invalidate("silo:overview").await;
            return Ok(ActionResult {
                ok: true,
                message: format!("deleted {total} object(s)"),
                redirect: None,
            });
        }
        if req.keys.len() == 1 {
            let key = &req.keys[0];
            let path = format!("/{bucket}/{}", encode_s3_key_path(key));
            let mut query: Vec<(&str, &str)> = Vec::new();
            if let Some(ref vid) = req.version_id
                && !vid.is_empty()
            {
                query.push(("versionId", vid.as_str()));
            }
            self.s3_request(Method::DELETE, &path, &query, Bytes::new(), None, &[])
                .await?;
            self.cache.invalidate("silo:overview").await;
            return Ok(ActionResult {
                ok: true,
                message: format!("deleted {key}"),
                redirect: None,
            });
        }
        let xml = serialize_delete_objects_xml(&req.keys)?;
        self.s3_request(
            Method::POST,
            &format!("/{bucket}"),
            &[("delete", "")],
            Bytes::from(xml),
            Some("application/xml"),
            &[],
        )
        .await?;
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("deleted {} object(s)", req.keys.len()),
            redirect: None,
        })
    }

    pub async fn list_multipart_uploads(
        &self,
        bucket: &str,
    ) -> BffResult<Vec<MultipartUploadItem>> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        let (_, xml) = self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("uploads", "")],
                Bytes::new(),
                None,
                &[],
            )
            .await?;
        parse_multipart_uploads_xml(&xml)
    }

    pub async fn list_multipart_parts(
        &self,
        bucket: &str,
        key: &str,
        upload_id: &str,
    ) -> BffResult<Vec<MultipartPartItem>> {
        if !validate_bucket(bucket) || !validate_s3_key(key) || upload_id.trim().is_empty() {
            return Err(BffError::bad_request("invalid bucket, key, or upload_id"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        let (_, xml) = self
            .s3_request(
                Method::GET,
                &path,
                &[("uploadId", upload_id)],
                Bytes::new(),
                None,
                &[],
            )
            .await?;
        parse_multipart_parts_xml(&xml)
    }

    pub async fn abort_multipart_upload(
        &self,
        bucket: &str,
        key: &str,
        upload_id: &str,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) || !validate_s3_key(key) || upload_id.trim().is_empty() {
            return Err(BffError::bad_request("invalid bucket, key, or upload_id"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        self.s3_request(
            Method::DELETE,
            &path,
            &[("uploadId", upload_id)],
            Bytes::new(),
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("aborted multipart upload for {key}"),
            redirect: None,
        })
    }

    /// Generates a SigV4 presigned URL backed by an STS token scoped strictly to the target object and HTTP method.
    pub async fn presign(&self, req: &PresignReq) -> BffResult<ShareLink> {
        if !validate_bucket(&req.bucket) || !validate_s3_key(&req.key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let method = match req.method.trim().to_ascii_uppercase().as_str() {
            "GET" => "GET",
            "PUT" => "PUT",
            "HEAD" => "HEAD",
            "DELETE" => "DELETE",
            other => {
                return Err(BffError::bad_request(format!(
                    "unsupported presign method: {other} (expected GET, PUT, HEAD, or DELETE)"
                )));
            }
        };
        let mut prefixes = BTreeMap::new();
        prefixes.insert(
            format!("{}/{}", req.bucket, req.key),
            SiloPrefixPermissions {
                read: method == "GET" || method == "HEAD",
                write: method == "PUT",
                delete: method == "DELETE",
            },
        );
        let scoped_access = SiloAccess {
            create_bucket: false,
            buckets: BTreeMap::new(),
            prefixes,
        };
        let requested_ttl = req.ttl_seconds.clamp(60, 7 * 86400);
        let creds = self
            .mint_s3_creds(Some(requested_ttl), Some(&scoped_access))
            .await?;
        let now = unix_now();
        let remaining = (creds.expires_at - now).max(1) as u64;
        let ttl = req.ttl_seconds.clamp(1, remaining.min(7 * 86400));
        let region = creds.region.as_deref().unwrap_or(&self.region);
        let url = build_presigned_url(
            &self.public_s3_url,
            region,
            &creds,
            method,
            &req.bucket,
            &req.key,
            ttl,
        )?;
        Ok(ShareLink {
            url,
            expires_at: now + ttl as i64,
            ttl_seconds: ttl,
            method: method.to_owned(),
        })
    }

    pub async fn put_lifecycle(
        &self,
        bucket: &str,
        rules: &[LifecycleRule],
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        if rules.is_empty() {
            match self
                .s3_request(
                    Method::DELETE,
                    &format!("/{bucket}"),
                    &[("lifecycle", "")],
                    Bytes::new(),
                    None,
                    &[],
                )
                .await
            {
                Ok(_) => {}
                Err(e) if e.0.status == 404 => {}
                Err(e) => return Err(e),
            }
            return Ok(ActionResult {
                ok: true,
                message: "lifecycle rules cleared".to_owned(),
                redirect: None,
            });
        }
        let xml = serialize_lifecycle_xml(rules)?;
        self.s3_request(
            Method::PUT,
            &format!("/{bucket}"),
            &[("lifecycle", "")],
            Bytes::from(xml),
            Some("application/xml"),
            &[],
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("saved {} lifecycle rule(s)", rules.len()),
            redirect: None,
        })
    }

    pub async fn put_cors(&self, bucket: &str, rules: &[CorsRule]) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        if rules.is_empty() {
            match self
                .s3_request(
                    Method::DELETE,
                    &format!("/{bucket}"),
                    &[("cors", "")],
                    Bytes::new(),
                    None,
                    &[],
                )
                .await
            {
                Ok(_) => {}
                Err(e) if e.0.status == 404 => {}
                Err(e) => return Err(e),
            }
            return Ok(ActionResult {
                ok: true,
                message: "CORS rules cleared".to_owned(),
                redirect: None,
            });
        }
        let xml = serialize_cors_xml(rules)?;
        self.s3_request(
            Method::PUT,
            &format!("/{bucket}"),
            &[("cors", "")],
            Bytes::from(xml),
            Some("application/xml"),
            &[],
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("saved {} CORS rule(s)", rules.len()),
            redirect: None,
        })
    }

    pub async fn put_bucket_policy(
        &self,
        bucket: &str,
        policy: Option<&str>,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        let cleaned = policy.map(str::trim).filter(|s| !s.is_empty());
        match cleaned {
            None => {
                match self
                    .s3_request(
                        Method::DELETE,
                        &format!("/{bucket}"),
                        &[("policy", "")],
                        Bytes::new(),
                        None,
                        &[],
                    )
                    .await
                {
                    Ok(_) => {}
                    Err(e) if e.0.status == 404 => {}
                    Err(e) => return Err(e),
                }
                Ok(ActionResult {
                    ok: true,
                    message: "bucket policy deleted".to_owned(),
                    redirect: None,
                })
            }
            Some(json_str) => {
                let parsed: serde_json::Value = serde_json::from_str(json_str)
                    .map_err(|e| BffError::bad_request(format!("invalid policy JSON: {e}")))?;
                if !parsed.is_object() {
                    return Err(BffError::bad_request("bucket policy must be a JSON object"));
                }
                self.s3_request(
                    Method::PUT,
                    &format!("/{bucket}"),
                    &[("policy", "")],
                    Bytes::from(json_str.to_owned()),
                    Some("application/json"),
                    &[],
                )
                .await?;
                Ok(ActionResult {
                    ok: true,
                    message: "bucket policy saved".to_owned(),
                    redirect: None,
                })
            }
        }
    }

    pub async fn put_bucket_encryption(
        &self,
        bucket: &str,
        enabled: bool,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        if !enabled {
            match self
                .s3_request(
                    Method::DELETE,
                    &format!("/{bucket}"),
                    &[("encryption", "")],
                    Bytes::new(),
                    None,
                    &[],
                )
                .await
            {
                Ok(_) => {}
                Err(e) if e.0.status == 404 => {}
                Err(e) => return Err(e),
            }
            return Ok(ActionResult {
                ok: true,
                message: "default bucket encryption disabled".to_owned(),
                redirect: None,
            });
        }
        let xml = r#"<ServerSideEncryptionConfiguration xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Rule><ApplyServerSideEncryptionByDefault><SSEAlgorithm>AES256</SSEAlgorithm></ApplyServerSideEncryptionByDefault></Rule></ServerSideEncryptionConfiguration>"#;
        self.s3_request(
            Method::PUT,
            &format!("/{bucket}"),
            &[("encryption", "")],
            Bytes::from(xml),
            Some("application/xml"),
            &[],
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: "default bucket encryption enabled (AES256)".to_owned(),
            redirect: None,
        })
    }

    pub async fn put_bucket_tags(
        &self,
        bucket: &str,
        tags: &BTreeMap<String, String>,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        for (k, v) in tags {
            if !is_valid_tag_key(k) || !is_valid_tag_value(v) {
                return Err(BffError::bad_request("invalid bucket tag key or value"));
            }
        }
        if tags.is_empty() {
            match self
                .s3_request(
                    Method::DELETE,
                    &format!("/{bucket}"),
                    &[("tagging", "")],
                    Bytes::new(),
                    None,
                    &[],
                )
                .await
            {
                Ok(_) => {}
                Err(e) if e.0.status == 404 => {}
                Err(e) => return Err(e),
            }
            return Ok(ActionResult {
                ok: true,
                message: "bucket tags cleared".to_owned(),
                redirect: None,
            });
        }
        let xml = serialize_tags_xml(tags)?;
        self.s3_request(
            Method::PUT,
            &format!("/{bucket}"),
            &[("tagging", "")],
            Bytes::from(xml),
            Some("application/xml"),
            &[],
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("saved {} bucket tag(s)", tags.len()),
            redirect: None,
        })
    }

    pub async fn list_keys(&self) -> BffResult<Vec<S3KeySummary>> {
        let url = format!("{}/api/v1/keys?all=true", self.control_url);
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &[]).await?;
        let arr = val
            .get("keys")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::with_capacity(arr.len());
        for k in arr {
            let revoked_at = k
                .get("revoked_at")
                .and_then(|v| v.as_i64())
                .filter(|t| *t > 0);
            let revoked =
                k.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false) || revoked_at.is_some();
            let access_key_id = k
                .get("access_key_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let name = k
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| access_key_id.clone());
            out.push(S3KeySummary {
                access_key_id,
                owner_sub: k
                    .get("subject")
                    .or_else(|| k.get("owner_sub"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("admin")
                    .to_owned(),
                name,
                revoked,
                revoked_at,
                created_at: k.get("created_at").and_then(parse_timestamp_opt),
                last_used_at: k.get("last_used_at").and_then(parse_timestamp_opt),
                expires_at: k.get("expires_at").and_then(parse_timestamp_opt),
            });
        }
        Ok(out)
    }

    pub async fn create_key(&self, req: &CreateAccessKeyReq) -> BffResult<CreatedAccessKey> {
        let url = format!("{}/api/v1/keys", self.control_url);
        let chosen_name = req.name.trim();
        let chosen_name = if chosen_name.is_empty() {
            "ui-key"
        } else {
            chosen_name
        };
        let mut body = serde_json::Map::new();
        body.insert(
            "name".to_owned(),
            serde_json::Value::String(chosen_name.chars().take(128).collect()),
        );
        if let Some(t) = req.ttl_seconds.filter(|&v| v > 0) {
            body.insert("ttl_seconds".to_owned(), serde_json::Value::from(t));
        }
        if let Some(ref access) = req.access
            && !access.is_empty()
        {
            body.insert(
                "access".to_owned(),
                serde_json::to_value(access).map_err(|e| BffError::bad_request(e.to_string()))?,
            );
        }

        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&serde_json::Value::Object(body)),
            &[],
        )
        .await?;
        Ok(CreatedAccessKey {
            access_key_id: val
                .get("access_key_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            secret_access_key: val
                .get("secret_access_key")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            name: val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(chosen_name)
                .to_owned(),
            expires_at: val.get("expires_at").and_then(parse_timestamp_opt),
        })
    }

    pub async fn revoke_key(&self, access_key_id: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/keys/{}",
            self.control_url,
            encode_segment(access_key_id)
        );
        let _ =
            send_text_with_token(&self.http, &self.token, Method::DELETE, &url, None, &[]).await?;
        Ok(ActionResult {
            ok: true,
            message: format!("removed access key {access_key_id}"),
            redirect: None,
        })
    }

    async fn s3_request(
        &self,
        method: Method,
        canonical_uri: &str,
        query: &[(&str, &str)],
        body: Bytes,
        content_type: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> BffResult<(reqwest::header::HeaderMap, String)> {
        let res = self
            .s3_request_stream(
                method,
                canonical_uri,
                query,
                body,
                content_type,
                extra_headers,
            )
            .await?;
        let resp_headers = res.headers().clone();
        let raw = res.bytes().await.unwrap_or_default();
        Ok((resp_headers, String::from_utf8_lossy(&raw).into_owned()))
    }

    async fn s3_request_stream(
        &self,
        method: Method,
        canonical_uri: &str,
        query: &[(&str, &str)],
        body: Bytes,
        content_type: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> BffResult<reqwest::Response> {
        for attempt in 0..2 {
            let creds = self.s3_creds(attempt == 1).await?;
            let parsed = Url::parse(&self.s3_url)
                .map_err(|e| BffError::internal(format!("invalid silo S3 URL: {e}")))?;
            let host = match parsed.port() {
                Some(p) => format!("{}:{p}", parsed.host_str().unwrap_or("127.0.0.1")),
                None => parsed.host_str().unwrap_or("127.0.0.1").to_owned(),
            };
            let now = Utc::now();
            let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
            let date_stamp = now.format("%Y%m%d").to_string();
            let payload_hash = hex::encode(Sha256::digest(&body));

            let mut sorted_q: Vec<(String, String)> = query
                .iter()
                .map(|(k, v)| (encode_segment(k), encode_segment(v)))
                .collect();
            sorted_q.sort();
            let canonical_query = sorted_q
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("&");

            let mut headers_map: BTreeMap<String, String> = BTreeMap::new();
            headers_map.insert("host".to_owned(), host.clone());
            headers_map.insert("x-amz-content-sha256".to_owned(), payload_hash.clone());
            headers_map.insert("x-amz-date".to_owned(), amz_date.clone());
            if !creds.session_token.is_empty() {
                headers_map.insert(
                    "x-amz-security-token".to_owned(),
                    creds.session_token.clone(),
                );
            }
            if let Some(ct) = content_type {
                headers_map.insert("content-type".to_owned(), ct.trim().to_owned());
            }
            for (k, v) in extra_headers {
                headers_map.insert(k.to_ascii_lowercase(), (*v).trim().to_owned());
            }

            let canonical_headers: String = headers_map
                .iter()
                .map(|(k, v)| format!("{k}:{v}\n"))
                .collect();
            let signed_headers: String = headers_map
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(";");
            let canonical_request = format!(
                "{}\n{}\n{}\n{}\n{}\n{}",
                method.as_str(),
                canonical_uri,
                canonical_query,
                canonical_headers,
                signed_headers,
                payload_hash
            );
            let scope = format!("{date_stamp}/{}/s3/aws4_request", self.region);
            let string_to_sign = format!(
                "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
                hex::encode(Sha256::digest(canonical_request.as_bytes()))
            );
            let sig = sigv4_sign(
                &creds.secret_access_key,
                &date_stamp,
                &self.region,
                &string_to_sign,
            );
            let auth = format!(
                "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={sig}",
                creds.access_key_id
            );

            let full_url = if canonical_query.is_empty() {
                format!("{}{}", self.s3_url, canonical_uri)
            } else {
                format!("{}{}?{}", self.s3_url, canonical_uri, canonical_query)
            };
            let mut req = self
                .http
                .request(method.clone(), &full_url)
                .header("x-amz-date", &amz_date)
                .header("x-amz-content-sha256", &payload_hash)
                .header("authorization", &auth);
            if !creds.session_token.is_empty() {
                req = req.header("x-amz-security-token", &creds.session_token);
            }
            for (k, v) in extra_headers {
                req = req.header(*k, *v);
            }
            if let Some(ct) = content_type {
                req = req.header("content-type", ct);
            }
            if !body.is_empty() {
                req = req.body(body.clone());
            }

            let res = req
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("S3 request failed: {e}")))?;
            let status = res.status();
            if (status == reqwest::StatusCode::FORBIDDEN
                || status == reqwest::StatusCode::UNAUTHORIZED)
                && attempt == 0
            {
                let _ = res.bytes().await;
                continue;
            }
            if !status.is_success() {
                let raw_bytes = res.bytes().await.unwrap_or_default();
                let text = String::from_utf8_lossy(&raw_bytes);
                return Err(BffError::from_upstream_response(status, &text));
            }
            return Ok(res);
        }
        Err(BffError::forbidden("S3 rejected request"))
    }
}

fn parse_timestamp_opt(v: &serde_json::Value) -> Option<String> {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| v.as_i64().map(epoch_to_iso))
        .filter(|s| !s.is_empty())
}

fn is_safe_header_value(val: &str) -> bool {
    !val.bytes().any(|b| b < 0x20 || b == 0x7f) && val.len() <= 1024
}

fn is_valid_meta_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn is_valid_tag_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && !key.starts_with('-')
        && !key
            .bytes()
            .any(|b| b == b'&' || b == b'=' || b < 0x20 || b == 0x7f)
}

fn is_valid_tag_value(val: &str) -> bool {
    val.len() <= 256
        && !val.starts_with('-')
        && !val
            .bytes()
            .any(|b| b == b'&' || b == b'=' || b < 0x20 || b == 0x7f)
}

fn sanitize_disposition_filename(key: &str) -> String {
    let base = key.rsplit('/').next().unwrap_or(key);
    let cleaned: String = base
        .chars()
        .filter(|&c| c >= ' ' && c != '\x7f' && c != '"' && c != '\\' && c != ';')
        .take(180)
        .collect();
    if cleaned.is_empty() {
        "download".to_owned()
    } else {
        cleaned
    }
}

fn infer_raw_content_type(key: &str, upstream: Option<&str>) -> &'static str {
    let lower = key.to_ascii_lowercase();
    if lower.ends_with(".png") {
        return "image/png";
    }
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        return "image/jpeg";
    }
    if lower.ends_with(".gif") {
        return "image/gif";
    }
    if lower.ends_with(".webp") {
        return "image/webp";
    }
    if lower.ends_with(".svg") {
        return "image/svg+xml";
    }
    if lower.ends_with(".pdf") {
        return "application/pdf";
    }
    if lower.ends_with(".mp3") {
        return "audio/mpeg";
    }
    if lower.ends_with(".wav") {
        return "audio/wav";
    }
    if lower.ends_with(".ogg") || lower.ends_with(".oga") {
        return "audio/ogg";
    }
    if lower.ends_with(".flac") {
        return "audio/flac";
    }
    if lower.ends_with(".m4a") {
        return "audio/mp4";
    }
    if lower.ends_with(".mp4") || lower.ends_with(".m4v") {
        return "video/mp4";
    }
    if lower.ends_with(".webm") {
        return "video/webm";
    }
    if lower.ends_with(".ogv") {
        return "video/ogg";
    }
    if lower.ends_with(".mov") {
        return "video/quicktime";
    }
    if let Some(ct) = upstream {
        let ct_low = ct.to_ascii_lowercase();
        if ct_low.starts_with("image/png") {
            return "image/png";
        }
        if ct_low.starts_with("image/jpeg") {
            return "image/jpeg";
        }
        if ct_low.starts_with("image/gif") {
            return "image/gif";
        }
        if ct_low.starts_with("image/webp") {
            return "image/webp";
        }
        if ct_low.starts_with("application/pdf") {
            return "application/pdf";
        }
        if ct_low.starts_with("audio/mpeg") {
            return "audio/mpeg";
        }
        if ct_low.starts_with("audio/wav") {
            return "audio/wav";
        }
        if ct_low.starts_with("audio/ogg") {
            return "audio/ogg";
        }
        if ct_low.starts_with("audio/flac") {
            return "audio/flac";
        }
        if ct_low.starts_with("audio/mp4") {
            return "audio/mp4";
        }
        if ct_low.starts_with("audio/webm") {
            return "audio/webm";
        }
        if ct_low.starts_with("video/mp4") {
            return "video/mp4";
        }
        if ct_low.starts_with("video/webm") {
            return "video/webm";
        }
        if ct_low.starts_with("video/ogg") {
            return "video/ogg";
        }
        if ct_low.starts_with("text/")
            || ct_low.contains("json")
            || ct_low.contains("xml")
            || ct_low.contains("yaml")
        {
            return "text/plain; charset=utf-8";
        }
    }
    if [
        ".txt", ".md", ".json", ".yaml", ".yml", ".toml", ".nix", ".lua", ".ts", ".js", ".py",
        ".rs", ".sh", ".log", ".csv", ".tsv", ".ini", ".sql", ".css", ".conf", ".cfg", ".env",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
    {
        return "text/plain; charset=utf-8";
    }
    "application/octet-stream"
}

fn encode_s3_key_path(key: &str) -> String {
    key.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(key).expect("HMAC key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn sigv4_sign(secret: &str, date_stamp: &str, region: &str, string_to_sign: &str) -> String {
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()))
}

fn build_presigned_url(
    base_url: &str,
    region: &str,
    creds: &EphemeralCreds,
    method: &str,
    bucket: &str,
    key: &str,
    ttl_seconds: u64,
) -> BffResult<String> {
    let parsed = Url::parse(base_url)
        .map_err(|e| BffError::internal(format!("invalid public S3 URL: {e}")))?;
    let host = match parsed.port() {
        Some(p) => format!("{}:{p}", parsed.host_str().unwrap_or("localhost")),
        None => parsed.host_str().unwrap_or("localhost").to_owned(),
    };
    let now = Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let cred_param = format!("{}/{scope}", creds.access_key_id);
    let canonical_uri = format!("/{bucket}/{}", encode_s3_key_path(key));

    let mut params = vec![
        ("X-Amz-Algorithm".to_owned(), "AWS4-HMAC-SHA256".to_owned()),
        ("X-Amz-Credential".to_owned(), cred_param),
        ("X-Amz-Date".to_owned(), amz_date.clone()),
        ("X-Amz-Expires".to_owned(), ttl_seconds.to_string()),
        ("X-Amz-SignedHeaders".to_owned(), "host".to_owned()),
    ];
    if !creds.session_token.is_empty() {
        params.push((
            "X-Amz-Security-Token".to_owned(),
            creds.session_token.clone(),
        ));
    }
    params.sort_by(|a, b| a.0.cmp(&b.0));
    let canonical_query = params
        .iter()
        .map(|(k, v)| format!("{}={}", encode_segment(k), encode_segment(v)))
        .collect::<Vec<_>>()
        .join("&");
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD"
    );
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical_request.as_bytes()))
    );
    let sig = sigv4_sign(
        &creds.secret_access_key,
        &date_stamp,
        region,
        &string_to_sign,
    );
    Ok(format!(
        "{}{canonical_uri}?{canonical_query}&X-Amz-Signature={sig}",
        base_url.trim_end_matches('/')
    ))
}

/// Parses Prometheus exposition text from `silo /metrics`.
pub fn parse_prometheus_metrics(text: &str) -> Option<SiloMetrics> {
    let mut metrics = SiloMetrics::default();
    let mut found = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(name) = parts.next() else { continue };
        let Some(val_str) = parts.next() else {
            continue;
        };
        let Ok(val) = val_str.parse::<u64>() else {
            continue;
        };
        let metric_name = name.split('{').next().unwrap_or(name);
        match metric_name {
            "silo_s3_requests_total" => {
                metrics.s3_requests_total = val;
                found = true;
            }
            "silo_s3_authz_denied_total" => {
                metrics.s3_authz_denied_total = val;
                found = true;
            }
            "silo_tokens_issued_total" => {
                metrics.tokens_issued_total = val;
                found = true;
            }
            _ => {}
        }
    }
    found.then_some(metrics)
}

/// Parses S3 `VersioningConfiguration` XML (`Enabled` / `Suspended` / `Disabled`).
pub fn parse_versioning_xml(xml: &str) -> String {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut in_status = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                in_status = e.name().as_ref() == b"Status";
            }
            Ok(Event::Text(e)) if in_status => {
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                if text.eq_ignore_ascii_case("enabled") {
                    return "Enabled".to_owned();
                }
                if text.eq_ignore_ascii_case("suspended") {
                    return "Suspended".to_owned();
                }
            }
            Ok(Event::End(_)) => in_status = false,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    "Disabled".to_owned()
}

/// Parses S3 `PolicyStatus` XML (`<IsPublic>true</IsPublic>`).
pub fn parse_policy_status_xml(xml: &str) -> bool {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut in_public = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                in_public = e.name().as_ref() == b"IsPublic";
            }
            Ok(Event::Text(e)) if in_public => {
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                return text.eq_ignore_ascii_case("true");
            }
            Ok(Event::End(_)) => in_public = false,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    false
}

/// Parses S3 `ServerSideEncryptionConfiguration` XML.
pub fn parse_encryption_xml(xml: &str) -> String {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut in_alg = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                in_alg = e.name().as_ref() == b"SSEAlgorithm";
            }
            Ok(Event::Text(e)) if in_alg => {
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                if !text.is_empty() {
                    return text;
                }
            }
            Ok(Event::End(_)) => in_alg = false,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    "Not configured".to_owned()
}

/// Parses S3 `CORSConfiguration` XML including `ExposeHeader` and `MaxAgeSeconds`.
pub fn parse_cors_xml(xml: &str) -> BffResult<Vec<CorsRule>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut rules = Vec::new();
    let mut in_rule = false;
    let mut cur_tag = String::new();
    let mut cur = CorsRule::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "CORSRule" {
                    in_rule = true;
                    cur = CorsRule::default();
                } else {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(e)) if in_rule => {
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                match cur_tag.as_str() {
                    "AllowedOrigin" => cur.origins.push(text),
                    "AllowedMethod" => cur.methods.push(text),
                    "AllowedHeader" => cur.headers.push(text),
                    "ExposeHeader" => cur.expose_headers.push(text),
                    "MaxAgeSeconds" => cur.max_age_seconds = text.parse().ok(),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "CORSRule" {
                    in_rule = false;
                    rules.push(std::mem::take(&mut cur));
                }
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(BffError::upstream(format!("malformed CORS XML: {e}"))),
            _ => {}
        }
    }
    Ok(rules)
}

/// Serializes `CorsRule` list to S3 `CORSConfiguration` XML.
pub fn serialize_cors_xml(rules: &[CorsRule]) -> BffResult<String> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let write_el =
        |w: &mut Writer<Cursor<Vec<u8>>>, tag: &str, val: &str| -> Result<(), quick_xml::Error> {
            w.write_event(Event::Start(BytesStart::new(tag)))?;
            w.write_event(Event::Text(BytesText::new(val)))?;
            w.write_event(Event::End(BytesEnd::new(tag)))?;
            Ok(())
        };

    let mut root = BytesStart::new("CORSConfiguration");
    root.push_attribute(("xmlns", "http://s3.amazonaws.com/doc/2006-03-01/"));
    writer
        .write_event(Event::Start(root))
        .map_err(|e| BffError::internal(e.to_string()))?;

    for rule in rules {
        writer
            .write_event(Event::Start(BytesStart::new("CORSRule")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        for origin in &rule.origins {
            write_el(&mut writer, "AllowedOrigin", origin)
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        for method in &rule.methods {
            write_el(&mut writer, "AllowedMethod", method)
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        for header in &rule.headers {
            write_el(&mut writer, "AllowedHeader", header)
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        for expose in &rule.expose_headers {
            write_el(&mut writer, "ExposeHeader", expose)
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if let Some(age) = rule.max_age_seconds {
            write_el(&mut writer, "MaxAgeSeconds", &age.to_string())
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        writer
            .write_event(Event::End(BytesEnd::new("CORSRule")))
            .map_err(|e| BffError::internal(e.to_string()))?;
    }

    writer
        .write_event(Event::End(BytesEnd::new("CORSConfiguration")))
        .map_err(|e| BffError::internal(e.to_string()))?;
    String::from_utf8(writer.into_inner().into_inner())
        .map_err(|e| BffError::internal(e.to_string()))
}

/// Parses S3 `ListMultipartUploadsResult` XML.
pub fn parse_multipart_uploads_xml(xml: &str) -> BffResult<Vec<MultipartUploadItem>> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut in_upload = false;
    let mut cur_tag = String::new();
    let mut buf = String::new();
    let mut cur = MultipartUploadItem::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                buf.clear();
                if name == "Upload" {
                    in_upload = true;
                    cur = MultipartUploadItem::default();
                } else {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(e)) => {
                if let Ok(t) = e.decode() {
                    buf.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Ok(name) = e.decode() {
                    buf.push_str(&decode_xml_entity(&name));
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Upload" {
                    in_upload = false;
                    if !cur.upload_id.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                } else if in_upload && !cur_tag.is_empty() && cur_tag == name {
                    let text = std::mem::take(&mut buf);
                    match cur_tag.as_str() {
                        "Key" => cur.key = text,
                        "UploadId" => cur.upload_id = text.trim().to_owned(),
                        "Initiated" => cur.initiated = Some(text.trim().to_owned()),
                        "StorageClass" => cur.storage_class = Some(text.trim().to_owned()),
                        _ => {}
                    }
                }
                cur_tag.clear();
                buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(BffError::upstream(format!(
                    "malformed multipart uploads XML: {e}"
                )));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Parses S3 `ListPartsResult` XML.
pub fn parse_multipart_parts_xml(xml: &str) -> BffResult<Vec<MultipartPartItem>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut out = Vec::new();
    let mut in_part = false;
    let mut cur_tag = String::new();
    let mut cur = MultipartPartItem::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Part" {
                    in_part = true;
                    cur = MultipartPartItem::default();
                } else {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(e)) if in_part => {
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                match cur_tag.as_str() {
                    "PartNumber" => cur.part_number = text.parse().unwrap_or(0),
                    "Size" => cur.size_bytes = text.parse().unwrap_or(0),
                    "ETag" => cur.etag = Some(text.trim_matches('"').to_owned()),
                    "LastModified" => cur.last_modified = Some(text),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Part" {
                    in_part = false;
                    if cur.part_number > 0 {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(BffError::upstream(format!(
                    "malformed multipart parts XML: {e}"
                )));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Parses S3 `ListObjectsV2` XML response using `quick-xml`.
pub fn parse_list_objects_xml(
    bucket: &str,
    prefix: &str,
    xml: &str,
) -> BffResult<ObjectListResult> {
    let mut reader = Reader::from_str(xml);
    let mut entries = Vec::new();
    let mut is_truncated = false;
    let mut next_token = None;
    let mut in_contents = false;
    let mut in_common_prefix = false;
    let mut cur_tag = String::new();
    let mut buf = String::new();
    let mut cur_obj = ObjectEntry::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                buf.clear();
                if name == "Contents" {
                    in_contents = true;
                    cur_obj = ObjectEntry::default();
                } else if name == "CommonPrefixes" {
                    in_common_prefix = true;
                } else {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(e)) => {
                if let Ok(text) = e.decode() {
                    buf.push_str(&text);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Ok(name) = e.decode() {
                    buf.push_str(&decode_xml_entity(&name));
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Contents" {
                    in_contents = false;
                    if !cur_obj.key.is_empty() && cur_obj.key != prefix {
                        entries.push(std::mem::take(&mut cur_obj));
                    }
                } else if name == "CommonPrefixes" {
                    in_common_prefix = false;
                } else if !cur_tag.is_empty() && cur_tag == name {
                    let text = std::mem::take(&mut buf);
                    if in_contents {
                        match cur_tag.as_str() {
                            "Key" => {
                                cur_obj.name =
                                    text.strip_prefix(prefix).unwrap_or(&text).to_owned();
                                cur_obj.key = text;
                            }
                            "Size" => cur_obj.size_bytes = text.trim().parse().unwrap_or(0),
                            "LastModified" => cur_obj.last_modified = Some(text.trim().to_owned()),
                            "ETag" => cur_obj.etag = Some(text.trim().trim_matches('"').to_owned()),
                            _ => {}
                        }
                    } else if in_common_prefix && cur_tag == "Prefix" {
                        if text != prefix {
                            let dname = text.strip_prefix(prefix).unwrap_or(&text).to_owned();
                            entries.push(ObjectEntry {
                                key: text,
                                name: dname,
                                is_dir: true,
                                ..Default::default()
                            });
                        }
                    } else if cur_tag == "IsTruncated" {
                        is_truncated = text.trim().eq_ignore_ascii_case("true");
                    } else if cur_tag == "NextContinuationToken" && !text.trim().is_empty() {
                        next_token = Some(text.trim().to_owned());
                    }
                }
                cur_tag.clear();
                buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(BffError::upstream(format!("malformed S3 list XML: {e}"))),
            _ => {}
        }
    }

    Ok(ObjectListResult {
        bucket: bucket.to_owned(),
        prefix: prefix.to_owned(),
        entries,
        next_continuation_token: next_token,
        is_truncated,
        versions: false,
        recursive: false,
    })
}

/// Parses S3 `ListObjectVersions` XML (`<Version>` and `<DeleteMarker>`).
pub fn parse_list_object_versions_xml(
    bucket: &str,
    prefix: &str,
    xml: &str,
) -> BffResult<ObjectListResult> {
    let mut reader = Reader::from_str(xml);
    let mut entries = Vec::new();
    let mut is_truncated = false;
    let mut next_key_marker: Option<String> = None;
    let mut next_ver_marker: Option<String> = None;
    let mut in_version = false;
    let mut in_delete_marker = false;
    let mut in_common_prefix = false;
    let mut cur_tag = String::new();
    let mut buf = String::new();
    let mut cur_obj = ObjectEntry::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                buf.clear();
                if name == "Version" {
                    in_version = true;
                    cur_obj = ObjectEntry::default();
                } else if name == "DeleteMarker" {
                    in_delete_marker = true;
                    cur_obj = ObjectEntry {
                        is_delete_marker: true,
                        ..Default::default()
                    };
                } else if name == "CommonPrefixes" {
                    in_common_prefix = true;
                } else {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(e)) => {
                if let Ok(text) = e.decode() {
                    buf.push_str(&text);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Ok(name) = e.decode() {
                    buf.push_str(&decode_xml_entity(&name));
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Version" || name == "DeleteMarker" {
                    in_version = false;
                    in_delete_marker = false;
                    if !cur_obj.key.is_empty() && cur_obj.key != prefix {
                        entries.push(std::mem::take(&mut cur_obj));
                    }
                } else if name == "CommonPrefixes" {
                    in_common_prefix = false;
                } else if !cur_tag.is_empty() && cur_tag == name {
                    let text = std::mem::take(&mut buf);
                    if in_version || in_delete_marker {
                        match cur_tag.as_str() {
                            "Key" => {
                                cur_obj.name =
                                    text.strip_prefix(prefix).unwrap_or(&text).to_owned();
                                cur_obj.key = text;
                            }
                            "Size" => cur_obj.size_bytes = text.trim().parse().unwrap_or(0),
                            "LastModified" => cur_obj.last_modified = Some(text.trim().to_owned()),
                            "ETag" => cur_obj.etag = Some(text.trim().trim_matches('"').to_owned()),
                            "VersionId" => cur_obj.version_id = Some(text.trim().to_owned()),
                            "IsLatest" => {
                                cur_obj.is_latest = !text.trim().eq_ignore_ascii_case("false")
                            }
                            _ => {}
                        }
                    } else if in_common_prefix && cur_tag == "Prefix" {
                        if text != prefix {
                            let dname = text.strip_prefix(prefix).unwrap_or(&text).to_owned();
                            entries.push(ObjectEntry {
                                key: text,
                                name: dname,
                                is_dir: true,
                                ..Default::default()
                            });
                        }
                    } else if cur_tag == "IsTruncated" {
                        is_truncated = text.trim().eq_ignore_ascii_case("true");
                    } else if cur_tag == "NextKeyMarker" && !text.trim().is_empty() {
                        next_key_marker = Some(text.trim().to_owned());
                    } else if cur_tag == "NextVersionIdMarker" && !text.trim().is_empty() {
                        next_ver_marker = Some(text.trim().to_owned());
                    }
                }
                cur_tag.clear();
                buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(BffError::upstream(format!(
                    "malformed S3 versions XML: {e}"
                )));
            }
            _ => {}
        }
    }

    let next_token = next_key_marker.map(|km| match next_ver_marker {
        Some(vm) => format!("{km}{VERSION_TOKEN_SEP}{vm}"),
        None => km,
    });

    Ok(ObjectListResult {
        bucket: bucket.to_owned(),
        prefix: prefix.to_owned(),
        entries,
        next_continuation_token: next_token,
        is_truncated,
        versions: true,
        recursive: false,
    })
}

/// Parses S3 `LifecycleConfiguration` XML preserving multipart abort, noncurrent, tags, size, and date rules.
pub fn parse_lifecycle_xml(xml: &str) -> BffResult<Vec<LifecycleRule>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut rules = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut cur = LifecycleRule::default();
    let mut in_rule = false;
    let mut tag_key = String::new();
    let mut tag_val = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Rule" {
                    in_rule = true;
                    cur = LifecycleRule {
                        status: "Enabled".to_owned(),
                        ..Default::default()
                    };
                } else if name == "Tag" {
                    tag_key.clear();
                    tag_val.clear();
                }
                stack.push(name);
            }
            Ok(Event::Text(e)) if in_rule => {
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                let leaf = stack.last().map(String::as_str).unwrap_or("");
                let parent = stack
                    .len()
                    .checked_sub(2)
                    .and_then(|i| stack.get(i))
                    .map(String::as_str)
                    .unwrap_or("");
                match (parent, leaf) {
                    ("Rule", "ID") => cur.id = text,
                    ("Rule", "Status") => cur.status = text,
                    ("Rule" | "Filter" | "And", "Prefix") => cur.prefix = text,
                    ("Expiration", "Days") => cur.expiry_days = text.parse().ok(),
                    ("Expiration", "Date") => cur.expiry_date = Some(text),
                    ("NoncurrentVersionExpiration", "NoncurrentDays") => {
                        cur.noncurrent_expiry_days = text.parse().ok();
                    }
                    ("AbortIncompleteMultipartUpload", "DaysAfterInitiation") => {
                        cur.abort_incomplete_multipart_days = text.parse().ok();
                    }
                    ("Filter" | "And", "ObjectSizeGreaterThan") => {
                        cur.object_size_greater_than = text.parse().ok();
                    }
                    ("Filter" | "And", "ObjectSizeLessThan") => {
                        cur.object_size_less_than = text.parse().ok();
                    }
                    ("Transition", "StorageClass") => cur.storage_class = Some(text),
                    ("Tag", "Key") => tag_key = text,
                    ("Tag", "Value") => tag_val = text,
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Tag" && !tag_key.is_empty() {
                    cur.filter_tags
                        .insert(std::mem::take(&mut tag_key), std::mem::take(&mut tag_val));
                } else if name == "Rule" {
                    in_rule = false;
                    rules.push(std::mem::take(&mut cur));
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(BffError::upstream(format!("malformed lifecycle XML: {e}"))),
            _ => {}
        }
    }
    Ok(rules)
}

pub fn build_lifecycle_xml(rules: &[LifecycleRule]) -> BffResult<String> {
    serialize_lifecycle_xml(rules)
}

/// Serializes `LifecycleRule` entries to S3 `LifecycleConfiguration` XML using `quick-xml`.
pub fn serialize_lifecycle_xml(rules: &[LifecycleRule]) -> BffResult<String> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let write_el =
        |w: &mut Writer<Cursor<Vec<u8>>>, tag: &str, val: &str| -> Result<(), quick_xml::Error> {
            w.write_event(Event::Start(BytesStart::new(tag)))?;
            w.write_event(Event::Text(BytesText::new(val)))?;
            w.write_event(Event::End(BytesEnd::new(tag)))?;
            Ok(())
        };

    writer
        .write_event(Event::Start(BytesStart::new("LifecycleConfiguration")))
        .map_err(|e| BffError::internal(format!("xml write error: {e}")))?;

    for rule in rules {
        writer
            .write_event(Event::Start(BytesStart::new("Rule")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        if !rule.id.is_empty() {
            write_el(&mut writer, "ID", &rule.id).map_err(|e| BffError::internal(e.to_string()))?;
        }
        write_el(
            &mut writer,
            "Status",
            if rule.status.is_empty() {
                "Enabled"
            } else {
                &rule.status
            },
        )
        .map_err(|e| BffError::internal(e.to_string()))?;

        writer
            .write_event(Event::Start(BytesStart::new("Filter")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        let predicate_count = usize::from(!rule.prefix.is_empty())
            + usize::from(rule.object_size_greater_than.is_some())
            + usize::from(rule.object_size_less_than.is_some())
            + rule.filter_tags.len();
        if predicate_count > 1 {
            writer
                .write_event(Event::Start(BytesStart::new("And")))
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if !rule.prefix.is_empty() || predicate_count == 0 {
            write_el(&mut writer, "Prefix", &rule.prefix)
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if let Some(gt) = rule.object_size_greater_than {
            write_el(&mut writer, "ObjectSizeGreaterThan", &gt.to_string())
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if let Some(lt) = rule.object_size_less_than {
            write_el(&mut writer, "ObjectSizeLessThan", &lt.to_string())
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        for (k, v) in &rule.filter_tags {
            writer
                .write_event(Event::Start(BytesStart::new("Tag")))
                .map_err(|e| BffError::internal(e.to_string()))?;
            write_el(&mut writer, "Key", k).map_err(|e| BffError::internal(e.to_string()))?;
            write_el(&mut writer, "Value", v).map_err(|e| BffError::internal(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new("Tag")))
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if predicate_count > 1 {
            writer
                .write_event(Event::End(BytesEnd::new("And")))
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        writer
            .write_event(Event::End(BytesEnd::new("Filter")))
            .map_err(|e| BffError::internal(e.to_string()))?;

        if rule.expiry_days.is_some() || rule.expiry_date.is_some() {
            writer
                .write_event(Event::Start(BytesStart::new("Expiration")))
                .map_err(|e| BffError::internal(e.to_string()))?;
            if let Some(days) = rule.expiry_days {
                write_el(&mut writer, "Days", &days.to_string())
                    .map_err(|e| BffError::internal(e.to_string()))?;
            }
            if let Some(ref date) = rule.expiry_date {
                write_el(&mut writer, "Date", date)
                    .map_err(|e| BffError::internal(e.to_string()))?;
            }
            writer
                .write_event(Event::End(BytesEnd::new("Expiration")))
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if let Some(nc) = rule.noncurrent_expiry_days {
            writer
                .write_event(Event::Start(BytesStart::new("NoncurrentVersionExpiration")))
                .map_err(|e| BffError::internal(e.to_string()))?;
            write_el(&mut writer, "NoncurrentDays", &nc.to_string())
                .map_err(|e| BffError::internal(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new("NoncurrentVersionExpiration")))
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if let Some(mpu) = rule.abort_incomplete_multipart_days {
            writer
                .write_event(Event::Start(BytesStart::new(
                    "AbortIncompleteMultipartUpload",
                )))
                .map_err(|e| BffError::internal(e.to_string()))?;
            write_el(&mut writer, "DaysAfterInitiation", &mpu.to_string())
                .map_err(|e| BffError::internal(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new("AbortIncompleteMultipartUpload")))
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        if let Some(ref sc) = rule.storage_class {
            writer
                .write_event(Event::Start(BytesStart::new("Transition")))
                .map_err(|e| BffError::internal(e.to_string()))?;
            write_el(&mut writer, "StorageClass", sc)
                .map_err(|e| BffError::internal(e.to_string()))?;
            writer
                .write_event(Event::End(BytesEnd::new("Transition")))
                .map_err(|e| BffError::internal(e.to_string()))?;
        }
        writer
            .write_event(Event::End(BytesEnd::new("Rule")))
            .map_err(|e| BffError::internal(e.to_string()))?;
    }

    writer
        .write_event(Event::End(BytesEnd::new("LifecycleConfiguration")))
        .map_err(|e| BffError::internal(e.to_string()))?;
    String::from_utf8(writer.into_inner().into_inner())
        .map_err(|e| BffError::internal(format!("utf8 xml error: {e}")))
}

pub fn serialize_delete_objects_xml(keys: &[String]) -> BffResult<String> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    writer
        .write_event(Event::Start(BytesStart::new("Delete")))
        .map_err(|e| BffError::internal(e.to_string()))?;
    for key in keys {
        writer
            .write_event(Event::Start(BytesStart::new("Object")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::Start(BytesStart::new("Key")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::Text(BytesText::new(key)))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::End(BytesEnd::new("Key")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::End(BytesEnd::new("Object")))
            .map_err(|e| BffError::internal(e.to_string()))?;
    }
    writer
        .write_event(Event::End(BytesEnd::new("Delete")))
        .map_err(|e| BffError::internal(e.to_string()))?;
    String::from_utf8(writer.into_inner().into_inner())
        .map_err(|e| BffError::internal(e.to_string()))
}

pub fn serialize_tags_xml(tags: &BTreeMap<String, String>) -> BffResult<String> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let mut root = BytesStart::new("Tagging");
    root.push_attribute(("xmlns", "http://s3.amazonaws.com/doc/2006-03-01/"));
    writer
        .write_event(Event::Start(root))
        .map_err(|e| BffError::internal(e.to_string()))?;
    writer
        .write_event(Event::Start(BytesStart::new("TagSet")))
        .map_err(|e| BffError::internal(e.to_string()))?;
    for (k, v) in tags {
        writer
            .write_event(Event::Start(BytesStart::new("Tag")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::Start(BytesStart::new("Key")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::Text(BytesText::new(k)))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::End(BytesEnd::new("Key")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::Start(BytesStart::new("Value")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::Text(BytesText::new(v)))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::End(BytesEnd::new("Value")))
            .map_err(|e| BffError::internal(e.to_string()))?;
        writer
            .write_event(Event::End(BytesEnd::new("Tag")))
            .map_err(|e| BffError::internal(e.to_string()))?;
    }
    writer
        .write_event(Event::End(BytesEnd::new("TagSet")))
        .map_err(|e| BffError::internal(e.to_string()))?;
    writer
        .write_event(Event::End(BytesEnd::new("Tagging")))
        .map_err(|e| BffError::internal(e.to_string()))?;
    String::from_utf8(writer.into_inner().into_inner())
        .map_err(|e| BffError::internal(e.to_string()))
}

fn decode_xml_entity(name: &str) -> String {
    match name {
        "amp" => "&".to_owned(),
        "lt" => "<".to_owned(),
        "gt" => ">".to_owned(),
        "quot" => "\"".to_owned(),
        "apos" => "'".to_owned(),
        other => {
            if let Some(hex) = other
                .strip_prefix("#x")
                .or_else(|| other.strip_prefix("#X"))
                && let Ok(code) = u32::from_str_radix(hex, 16)
                && let Some(ch) = char::from_u32(code)
            {
                return ch.to_string();
            }
            if let Some(dec) = other.strip_prefix('#')
                && let Ok(code) = dec.parse::<u32>()
                && let Some(ch) = char::from_u32(code)
            {
                return ch.to_string();
            }
            format!("&{other};")
        }
    }
}

pub fn parse_tags_xml(xml: &str) -> BffResult<BTreeMap<String, String>> {
    let mut reader = Reader::from_str(xml);
    let mut out = BTreeMap::new();
    let mut cur_tag = String::new();
    let mut key = String::new();
    let mut val = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                cur_tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if cur_tag == "Tag" {
                    key.clear();
                    val.clear();
                }
            }
            Ok(Event::Text(e)) => {
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                if cur_tag == "Key" {
                    key.push_str(&text);
                } else if cur_tag == "Value" {
                    val.push_str(&text);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                let name = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                let decoded = decode_xml_entity(&name);
                if cur_tag == "Key" {
                    key.push_str(&decoded);
                } else if cur_tag == "Value" {
                    val.push_str(&decoded);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Tag" {
                    let k = std::mem::take(&mut key).trim().to_owned();
                    let v = std::mem::take(&mut val).trim().to_owned();
                    if !k.is_empty() {
                        out.insert(k, v);
                    }
                }
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(BffError::upstream(format!("malformed tags XML: {e}"))),
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn parses_versioning_cors_policy_status_and_encryption_xml() {
        assert_eq!(
            parse_versioning_xml(
                "<VersioningConfiguration><Status>Enabled</Status></VersioningConfiguration>"
            ),
            "Enabled"
        );
        assert_eq!(
            parse_versioning_xml(
                "<VersioningConfiguration><Status>Suspended</Status></VersioningConfiguration>"
            ),
            "Suspended"
        );
        assert_eq!(
            parse_versioning_xml("<VersioningConfiguration/>"),
            "Disabled"
        );
        assert!(parse_policy_status_xml(
            "<PolicyStatus><IsPublic>true</IsPublic></PolicyStatus>"
        ));
        assert!(!parse_policy_status_xml(
            "<PolicyStatus><IsPublic>false</IsPublic></PolicyStatus>"
        ));
        assert_eq!(
            parse_encryption_xml(
                "<ServerSideEncryptionConfiguration><Rule><ApplyServerSideEncryptionByDefault><SSEAlgorithm>AES256</SSEAlgorithm></ApplyServerSideEncryptionByDefault></Rule></ServerSideEncryptionConfiguration>"
            ),
            "AES256"
        );

        let rules = vec![CorsRule {
            origins: vec!["https://silo.bresilla.com".into()],
            methods: vec!["GET".into(), "PUT".into()],
            headers: vec!["*".into()],
            expose_headers: vec!["ETag".into(), "x-amz-version-id".into()],
            max_age_seconds: Some(3600),
        }];
        let xml = serialize_cors_xml(&rules).unwrap();
        let parsed = parse_cors_xml(&xml).unwrap();
        assert_eq!(parsed, rules);
    }

    #[test]
    fn parses_multipart_uploads_parts_and_prometheus_metrics() {
        let uploads_xml = r#"<ListMultipartUploadsResult>
            <Upload>
                <Key>backups/2026 &amp; final.tar</Key>
                <UploadId>up-123</UploadId>
                <Initiated>2026-12-01T10:00:00Z</Initiated>
                <StorageClass>STANDARD</StorageClass>
            </Upload>
        </ListMultipartUploadsResult>"#;
        let uploads = parse_multipart_uploads_xml(uploads_xml).unwrap();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].key, "backups/2026 & final.tar");
        assert_eq!(uploads[0].upload_id, "up-123");

        let parts_xml = r#"<ListPartsResult>
            <Part>
                <PartNumber>1</PartNumber>
                <LastModified>2026-12-01T10:01:00Z</LastModified>
                <ETag>"etag1"</ETag>
                <Size>5242880</Size>
            </Part>
        </ListPartsResult>"#;
        let parts = parse_multipart_parts_xml(parts_xml).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].part_number, 1);
        assert_eq!(parts[0].size_bytes, 5_242_880);
        assert_eq!(parts[0].etag.as_deref(), Some("etag1"));

        let prom = "# HELP silo_s3_requests_total Total\n\
            # TYPE silo_s3_requests_total counter\n\
            silo_s3_requests_total 421\n\
            silo_s3_authz_denied_total 3\n\
            silo_tokens_issued_total 19\n";
        let m = parse_prometheus_metrics(prom).unwrap();
        assert_eq!(m.s3_requests_total, 421);
        assert_eq!(m.s3_authz_denied_total, 3);
        assert_eq!(m.tokens_issued_total, 19);
    }

    #[test]
    fn parses_versions_and_delete_markers_xml() {
        let xml = r#"<ListVersionsResult>
            <IsTruncated>true</IsTruncated>
            <NextKeyMarker>docs/a.txt</NextKeyMarker>
            <NextVersionIdMarker>v2</NextVersionIdMarker>
            <CommonPrefixes><Prefix>docs/sub/</Prefix></CommonPrefixes>
            <Version>
                <Key>docs/a.txt</Key>
                <VersionId>v2</VersionId>
                <IsLatest>true</IsLatest>
                <LastModified>2026-12-01T00:00:00Z</LastModified>
                <ETag>"abc123"</ETag>
                <Size>42</Size>
            </Version>
            <DeleteMarker>
                <Key>docs/old.txt</Key>
                <VersionId>dm1</VersionId>
                <IsLatest>false</IsLatest>
                <LastModified>2026-11-30T00:00:00Z</LastModified>
            </DeleteMarker>
        </ListVersionsResult>"#;
        let res = parse_list_object_versions_xml("media", "docs/", xml).unwrap();
        assert!(res.versions);
        assert!(res.is_truncated);
        assert_eq!(
            res.next_continuation_token.as_deref(),
            Some("docs/a.txt\u{1f}v2")
        );
        assert_eq!(res.entries.len(), 3);
        assert!(res.entries[0].is_dir);
        assert_eq!(res.entries[0].name, "sub/");
        assert!(!res.entries[1].is_delete_marker);
        assert_eq!(res.entries[1].version_id.as_deref(), Some("v2"));
        assert_eq!(res.entries[1].size_bytes, 42);
        assert!(res.entries[2].is_delete_marker);
        assert!(!res.entries[2].is_latest);
        assert_eq!(res.entries[2].version_id.as_deref(), Some("dm1"));
    }

    #[test]
    fn roundtrips_tags_xml_and_sanitizes_disposition() {
        let mut tags = BTreeMap::new();
        tags.insert("env".to_owned(), "prod".to_owned());
        tags.insert("team".to_owned(), "core & infra".to_owned());
        let xml = serialize_tags_xml(&tags).unwrap();
        let parsed = parse_tags_xml(&xml).unwrap();
        assert_eq!(parsed, tags);

        assert_eq!(
            sanitize_disposition_filename("dir/evil\r\n\";name.txt"),
            "evilname.txt"
        );
    }

    #[test]
    fn ssh_proxy_headers_include_user_and_groups() {
        let id = Identity {
            user: Some("bresilla".into()),
            roles: BTreeSet::from(["silo_admin".into(), "admin".into()]),
        };
        let hdrs = ssh_proxy_headers(&id).unwrap();
        assert_eq!(
            hdrs[0],
            ("X-Forwarded-Preferred-Username", "bresilla".into())
        );
        assert_eq!(hdrs[1].0, "X-Forwarded-Groups");
        assert!(hdrs[1].1.contains("silo_admin"));
    }

    #[tokio::test]
    async fn create_key_and_presign_send_strict_silo_payloads() {
        use axum::routing::post as axum_post;
        use serde_json::Value;
        use std::sync::Mutex;

        #[derive(Default, Clone)]
        struct SeenSsh {
            user: Option<String>,
            groups: Option<String>,
            has_auth: bool,
        }

        let seen_key_body: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let seen_sts_body: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let seen_ssh_hdrs: Arc<Mutex<SeenSsh>> = Arc::new(Mutex::new(SeenSsh::default()));

        let kb = Arc::clone(&seen_key_body);
        let sb = Arc::clone(&seen_sts_body);
        let sh = Arc::clone(&seen_ssh_hdrs);

        let app = Router::new()
            .route(
                "/api/v1/keys",
                axum_post(move |Json(val): Json<Value>| {
                    let kb = Arc::clone(&kb);
                    async move {
                        *kb.lock().unwrap() = Some(val);
                        Json(serde_json::json!({
                            "access_key_id": "SILO123",
                            "secret_access_key": "sec123",
                            "name": "backup"
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/auth/s3-credentials",
                axum_post(move |Json(val): Json<Value>| {
                    let sb = Arc::clone(&sb);
                    async move {
                        *sb.lock().unwrap() = Some(val);
                        Json(serde_json::json!({
                            "access_key_id": "SILT123",
                            "secret_access_key": "sec",
                            "session_token": "tok",
                            "expires_at": unix_now() + 3600
                        }))
                    }
                }),
            )
            .route(
                "/api/v1/auth/ssh-keys",
                get(move |headers: HeaderMap| {
                    let sh = Arc::clone(&sh);
                    async move {
                        let user = headers
                            .get("x-forwarded-preferred-username")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        let groups = headers
                            .get("x-forwarded-groups")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        let has_auth = headers.contains_key(header::AUTHORIZATION);
                        *sh.lock().unwrap() = SeenSsh {
                            user,
                            groups,
                            has_auth,
                        };
                        Json(serde_json::json!({"ssh_keys": []}))
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let base = format!("http://{addr}");
        let plugin = SiloPlugin::new(SiloPluginConfig {
            control_url: base.clone(),
            s3_url: base,
            public_s3_url: Some("https://silo.bresilla.com".into()),
            region: "us-east-1".into(),
            token_file: None,
        });
        let backend = plugin.backend(
            reqwest::Client::new(),
            BffCache::new(Duration::from_secs(5), 32),
        );

        backend
            .create_key(&CreateAccessKeyReq {
                name: "backup".into(),
                ttl_seconds: Some(86400),
                access: None,
            })
            .await
            .unwrap();
        let kbody = seen_key_body.lock().unwrap().clone().unwrap();
        let obj = kbody.as_object().unwrap();
        assert_eq!(obj.len(), 2);
        assert_eq!(obj.get("name").and_then(|v| v.as_str()), Some("backup"));
        assert_eq!(obj.get("ttl_seconds").and_then(|v| v.as_u64()), Some(86400));

        let link = backend
            .presign(&PresignReq {
                bucket: "media".into(),
                key: "dir/file.bin".into(),
                method: "DELETE".into(),
                ttl_seconds: 600,
            })
            .await
            .unwrap();
        assert_eq!(link.method, "DELETE");
        let sbody = seen_sts_body.lock().unwrap().clone().unwrap();
        assert_eq!(
            sbody["access"]["prefixes"]["media/dir/file.bin"]["delete"],
            serde_json::json!(true)
        );
        assert_eq!(
            sbody["access"]["prefixes"]["media/dir/file.bin"]["read"],
            serde_json::json!(false)
        );

        let id = Identity {
            user: Some("alice".into()),
            roles: BTreeSet::from(["silo_admin".into()]),
        };
        let _ = plugin.list_ssh_keys(id).unwrap().await.unwrap();
        let seen = seen_ssh_hdrs.lock().unwrap().clone();
        assert_eq!(seen.user.as_deref(), Some("alice"));
        assert_eq!(seen.groups.as_deref(), Some("silo_admin"));
        assert!(!seen.has_auth);
    }
}

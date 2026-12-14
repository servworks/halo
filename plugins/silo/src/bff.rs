//! BFF plugin, control client, and native SigV4 S3 client with STS presigning for `silo`.

use crate::protocol::{
    BatchDeleteReq, BucketConfig, BucketSummary, ClusterInfo, CopyObjectReq, CorsRule,
    CreateAccessKeyReq, CreateBucketReq, CreateFolderReq, CreatedAccessKey, DiskInfo, IdpProvider,
    LifecyclePutReq, LifecycleRule, ObjectEntry, ObjectListResult, ObjectStat, ObjectTagsReq,
    PresignReq, S3KeySummary, ServerNodeInfo, ShareLink, SiloClusterStatus, SiloOverview,
    UpdateBucketReq,
};
use axum::{
    Json, Router,
    extract::{Multipart, Path as AxumPath, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use bytes::Bytes;
use chrono::Utc;
use halo_core::format::{
    epoch_to_iso, parse_iso_to_epoch, parse_ttl, validate_bucket, validate_s3_key,
    validate_s3_prefix,
};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    check_readyz, env_cred_or_path, env_str, fetch_readyz, proxy_add_ssh_key, proxy_delete_ssh_key,
    proxy_list_ssh_keys, send_json_with_token, send_text_with_token, unix_now,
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
use tokio::sync::RwLock;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

const VERSION_TOKEN_SEP: char = '\u{1f}';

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
    token: TokenFileLoader,
}

impl SiloPlugin {
    pub fn new(config: SiloPluginConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let token = TokenFileLoader::new(config.token_file.clone());
        Self {
            config,
            http,
            token,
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
                "/bff/v1/silo/buckets/{bucket}/lifecycle",
                put(silo_put_lifecycle),
            )
            .route("/bff/v1/silo/presign", post(silo_presign))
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

    fn list_ssh_keys(&self, _id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(async move {
            proxy_list_ssh_keys(&self.http, &self.token, &self.config.control_url, &[]).await
        }))
    }

    fn add_ssh_key(
        &self,
        _id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            proxy_add_ssh_key(&self.http, &self.token, &self.config.control_url, &req, &[]).await
        }))
    }

    fn delete_ssh_key(
        &self,
        _id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        Some(Box::pin(async move {
            proxy_delete_ssh_key(
                &self.http,
                &self.token,
                &self.config.control_url,
                &key_id,
                &[],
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
    Ok(Json(
        state
            .backend
            .list_objects(&bucket, &q.prefix, q.token.as_deref(), versions)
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
    serve_object_bytes(
        &state.backend,
        &bucket,
        &q.key,
        q.version_id.as_deref(),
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
    serve_object_bytes(
        &state.backend,
        &bucket,
        &q.key,
        q.version_id.as_deref(),
        false,
    )
    .await
}

async fn serve_object_bytes(
    backend: &SiloBackend,
    bucket: &str,
    key: &str,
    version_id: Option<&str>,
    inline: bool,
) -> BffResult<Response> {
    let (s3_headers, bytes) = backend.download_object(bucket, key, version_id).await?;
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
    let mut resp = (StatusCode::OK, bytes).into_response();
    let hdrs = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(content_type) {
        hdrs.insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&disp) {
        hdrs.insert(header::CONTENT_DISPOSITION, v);
    }
    hdrs.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'; img-src 'self'"),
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
    let mut content_type: Option<String> = None;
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
            Some("file") => {
                if let Some(fname) = field.file_name() {
                    file_name = fname.to_owned();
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
    Ok(Json(
        state
            .backend
            .upload_object(&bucket, &final_key, content_type.as_deref(), body)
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

async fn silo_presign(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PresignReq>,
) -> BffResult<Json<ShareLink>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.presign(&req).await?))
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
    token: TokenFileLoader,
    creds: RwLock<Option<EphemeralCreds>>,
    cache: BffCache,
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
            token,
            creds: RwLock::new(None),
            cache,
        }
    }

    async fn mint_s3_creds(&self, ttl_seconds: Option<u64>) -> BffResult<EphemeralCreds> {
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
        let payload = match ttl_seconds {
            Some(ttl) => serde_json::json!({ "ttl_seconds": ttl }),
            None => serde_json::json!({}),
        };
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

    /// Mints or returns cached ephemeral STS S3 credentials via `/api/v1/auth/s3-credentials`.
    async fn s3_creds(&self, force_refresh: bool) -> BffResult<EphemeralCreds> {
        let now = unix_now();
        if !force_refresh
            && let Some(c) = self.creds.read().await.as_ref()
            && c.expires_at > now + 30
        {
            return Ok(c.clone());
        }
        let creds = self.mint_s3_creds(None).await?;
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

    pub async fn overview(&self) -> BffResult<SiloOverview> {
        const KEY: &str = "silo:overview";
        if let Some(ov) = self.cache.get_json::<SiloOverview>(KEY).await {
            return Ok(ov);
        }
        let url = format!("{}/api/v1/buckets", self.control_url);
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &[]).await?;
        let readyz = fetch_readyz(&self.http, &self.control_url, "silo").await;
        let arr = val
            .get("buckets")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut total_used = 0u64;
        let mut buckets = Vec::with_capacity(arr.len());
        for b in arr {
            let name = b
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            if name.is_empty() {
                continue;
            }
            let detail_url = format!(
                "{}/api/v1/buckets/{}",
                self.control_url,
                encode_segment(&name)
            );
            let detail = send_json_with_token::<serde_json::Value>(
                &self.http,
                &self.token,
                Method::GET,
                &detail_url,
                None,
                &[],
            )
            .await
            .unwrap_or_else(|_| b.clone());
            let counts = self.count_bucket_objects(&name).await;
            let versioning_s3 = self.get_versioning(&name).await;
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
            if let Some(u) = used {
                total_used = total_used.saturating_add(u);
            }
            let public_read = detail
                .get("public_read")
                .or_else(|| b.get("public_read"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let anonymous = detail
                .get("anonymous")
                .or_else(|| b.get("anonymous"))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if public_read {
                        "download".to_owned()
                    } else {
                        "none".to_owned()
                    }
                });

            buckets.push(BucketSummary {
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
            });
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
        let readyz = fetch_readyz(&self.http, &self.control_url, "silo").await;
        let latency_ms = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        let ready = matches!(
            readyz.status.as_str(),
            "ready" | "ok" | "online" | "healthy"
        );

        let ov = self.overview().await.unwrap_or_default();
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
        let val: serde_json::Value =
            send_json_with_token(&self.http, &self.token, Method::GET, &url, None, &[]).await?;
        let versioning_s3 = self.get_versioning(bucket).await;
        let versioning = if versioning_s3 != "Disabled" {
            versioning_s3
        } else {
            val.get("versioning")
                .and_then(|v| v.as_str())
                .unwrap_or("Disabled")
                .to_owned()
        };
        let lifecycle_rules = match self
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
        };
        let cors_rules = self.get_cors(bucket).await;
        let counts = self.count_bucket_objects(bucket).await;
        let public_read = val
            .get("public_read")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let anonymous = val
            .get("anonymous")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if public_read {
                    "download".to_owned()
                } else {
                    "none".to_owned()
                }
            });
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
            encryption: val
                .get("encryption")
                .and_then(|v| v.as_str())
                .unwrap_or("Not configured")
                .to_owned(),
            object_lock_enabled: val
                .get("object_lock_enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            default_retention: val
                .get("default_retention")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            lifecycle_rules,
            cors_rules,
            event_rules: Vec::new(),
        })
    }

    pub async fn create_bucket(&self, req: &CreateBucketReq) -> BffResult<ActionResult> {
        if !validate_bucket(&req.name) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        let mut extra_headers: Vec<(&str, &str)> = Vec::new();
        if req.object_lock {
            extra_headers.push(("x-amz-bucket-object-lock-enabled", "true"));
        }
        self.s3_request(
            Method::PUT,
            &format!("/{}", req.name),
            &[],
            Bytes::new(),
            None,
            &extra_headers,
        )
        .await?;
        if req.versioning || req.object_lock {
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
        if let Some(ref policy) = req.anonymous {
            if policy.eq_ignore_ascii_case("upload") {
                return Err(BffError::bad_request(
                    "silo supports private (none) or public-read (download) buckets",
                ));
            }
            let pr =
                policy.eq_ignore_ascii_case("download") || policy.eq_ignore_ascii_case("public");
            body.insert("public_read".to_owned(), serde_json::Value::Bool(pr));
        } else if let Some(pr) = req.public_read {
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
            let Ok(list) = self.list_objects(bucket, "", token.as_deref(), true).await else {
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

        let mut query = vec![("list-type", "2"), ("delimiter", "/"), ("max-keys", "200")];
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
        parse_list_objects_xml(bucket, prefix, &body)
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
            etag,
            last_modified,
            version_id: version_id_out,
            storage_class,
            metadata,
            tags,
        })
    }

    pub async fn download_object(
        &self,
        bucket: &str,
        key: &str,
        version_id: Option<&str>,
    ) -> BffResult<(reqwest::header::HeaderMap, Bytes)> {
        if !validate_bucket(bucket) || !validate_s3_key(key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        let mut query: Vec<(&str, &str)> = Vec::new();
        if let Some(vid) = version_id.filter(|s| !s.is_empty()) {
            query.push(("versionId", vid));
        }
        self.s3_request_raw(Method::GET, &path, &query, Bytes::new(), None, &[])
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
        let copy_source = format!(
            "/{}/{}",
            encode_segment(bucket),
            encode_s3_key_path(&req.key)
        );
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
        Ok(ActionResult {
            ok: true,
            message: if req.move_object {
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
        body: Bytes,
    ) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) || !validate_s3_key(key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        self.s3_request(Method::PUT, &path, &[], body, content_type, &[])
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
                message: format!("deleted {} object(s)", total),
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

    /// Generates a SigV4 presigned URL clamped strictly to the ephemeral STS credential expiry.
    pub async fn presign(&self, req: &PresignReq) -> BffResult<ShareLink> {
        if !validate_bucket(&req.bucket) || !validate_s3_key(&req.key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let method = if req.method.eq_ignore_ascii_case("PUT") {
            "PUT"
        } else {
            "GET"
        };
        let requested_ttl = req.ttl_seconds.clamp(60, 7 * 86400);
        let creds = self.mint_s3_creds(Some(requested_ttl)).await?;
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
            let scopes = k
                .get("scopes")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let revoked_at = k
                .get("revoked_at")
                .and_then(|v| v.as_i64())
                .filter(|t| *t > 0);
            let revoked =
                k.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false) || revoked_at.is_some();
            let ephemeral = k
                .get("is_ephemeral")
                .or_else(|| k.get("ephemeral"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let access_key_id = k
                .get("access_key_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let description = k
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let name = k
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if !description.is_empty() {
                        description.clone()
                    } else {
                        access_key_id.clone()
                    }
                });
            out.push(S3KeySummary {
                access_key_id,
                owner_sub: k
                    .get("owner_sub")
                    .or_else(|| k.get("subject"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("admin")
                    .to_owned(),
                name,
                description,
                revoked,
                revoked_at,
                ephemeral,
                scopes,
                created_at: k.get("created_at").and_then(parse_timestamp_opt),
                last_used_at: k.get("last_used_at").and_then(parse_timestamp_opt),
                expires_at: k.get("expires_at").and_then(parse_timestamp_opt),
            });
        }
        Ok(out)
    }

    pub async fn create_key(&self, req: &CreateAccessKeyReq) -> BffResult<CreatedAccessKey> {
        let url = format!("{}/api/v1/keys", self.control_url);
        let chosen_name = if !req.name.trim().is_empty() {
            req.name.trim()
        } else if !req.description.trim().is_empty() {
            req.description.trim()
        } else {
            "ui-key"
        };
        let mut body = serde_json::Map::new();
        body.insert(
            "name".to_owned(),
            serde_json::Value::String(chosen_name.chars().take(128).collect()),
        );
        if !req.description.trim().is_empty() {
            body.insert(
                "description".to_owned(),
                serde_json::Value::String(req.description.trim().to_owned()),
            );
        }
        if let Some(ak) = req
            .access_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            body.insert(
                "access_key_id".to_owned(),
                serde_json::Value::String(ak.to_owned()),
            );
        }
        if let Some(sk) = req
            .secret_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if sk.len() < 8 {
                return Err(BffError::bad_request(
                    "secret key must be at least 8 characters",
                ));
            }
            body.insert(
                "secret_access_key".to_owned(),
                serde_json::Value::String(sk.to_owned()),
            );
        }
        if !req.scopes.is_empty() {
            body.insert(
                "scopes".to_owned(),
                serde_json::Value::Array(
                    req.scopes
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            );
        }
        let ttl = req.ttl_seconds.or_else(|| {
            req.expiry
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|exp| {
                    parse_ttl(exp).ok().or_else(|| {
                        let epoch = parse_iso_to_epoch(exp)?;
                        let delta = epoch - unix_now();
                        (delta > 0).then_some(delta as u64)
                    })
                })
        });
        if let Some(t) = ttl {
            body.insert("ttl_seconds".to_owned(), serde_json::Value::from(t));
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

    pub async fn list_ssh_keys(&self) -> BffResult<Vec<SshKeyItem>> {
        proxy_list_ssh_keys(&self.http, &self.token, &self.control_url, &[]).await
    }

    pub async fn add_ssh_key(&self, req: &CreateSshKeyReq) -> BffResult<SshKeyItem> {
        proxy_add_ssh_key(&self.http, &self.token, &self.control_url, req, &[]).await
    }

    pub async fn delete_ssh_key(&self, id: &str) -> BffResult<()> {
        proxy_delete_ssh_key(&self.http, &self.token, &self.control_url, id, &[]).await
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
        let (headers, raw) = self
            .s3_request_raw(
                method,
                canonical_uri,
                query,
                body,
                content_type,
                extra_headers,
            )
            .await?;
        Ok((headers, String::from_utf8_lossy(&raw).into_owned()))
    }

    async fn s3_request_raw(
        &self,
        method: Method,
        canonical_uri: &str,
        query: &[(&str, &str)],
        body: Bytes,
        content_type: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> BffResult<(reqwest::header::HeaderMap, Bytes)> {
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
            let resp_headers = res.headers().clone();
            let raw_bytes = res.bytes().await.unwrap_or_default();
            if (status == reqwest::StatusCode::FORBIDDEN
                || status == reqwest::StatusCode::UNAUTHORIZED)
                && attempt == 0
            {
                continue;
            }
            if !status.is_success() {
                let text = String::from_utf8_lossy(&raw_bytes);
                return Err(BffError::from_upstream_response(status, &text));
            }
            return Ok((resp_headers, raw_bytes));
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
        ".rs", ".sh", ".log", ".csv", ".ini",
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

/// Parses S3 `CORSConfiguration` XML.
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

    #[test]
    fn parses_versioning_and_cors_xml() {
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

        let cors_xml = r#"<CORSConfiguration><CORSRule><AllowedOrigin>https://silo.bresilla.com</AllowedOrigin><AllowedMethod>GET</AllowedMethod><AllowedMethod>PUT</AllowedMethod><AllowedHeader>*</AllowedHeader><MaxAgeSeconds>3600</MaxAgeSeconds></CORSRule></CORSConfiguration>"#;
        let cors = parse_cors_xml(cors_xml).unwrap();
        assert_eq!(cors.len(), 1);
        assert_eq!(cors[0].origins, vec!["https://silo.bresilla.com"]);
        assert_eq!(cors[0].methods, vec!["GET", "PUT"]);
        assert_eq!(cors[0].max_age_seconds, Some(3600));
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
}

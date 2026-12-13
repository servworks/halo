//! BFF plugin, control client, and native SigV4 S3 client with STS presigning for `silo`.

use crate::protocol::{
    BatchDeleteReq, BucketConfig, BucketSummary, CreateAccessKeyReq, CreateBucketReq,
    CreatedAccessKey, LifecyclePutReq, LifecycleRule, ObjectEntry, ObjectListResult, ObjectStat,
    PresignReq, S3KeySummary, ShareLink, SiloClusterStatus, SiloOverview, UpdateBucketReq,
};
use axum::{
    Json, Router,
    extract::{Multipart, Path as AxumPath, Query, State},
    http::HeaderMap,
    routing::{delete, get, post, put},
};
use bytes::Bytes;
use chrono::Utc;
use halo_core::format::{validate_bucket, validate_s3_key, validate_s3_prefix};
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
use std::time::Duration;
use tokio::sync::RwLock;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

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
        cfg.public_s3_url = env_str("SILO_PUBLIC_S3_URL");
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

async fn silo_overview(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<SiloOverview>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.overview().await?))
}

async fn silo_bucket_config(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
) -> BffResult<Json<BucketConfig>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.bucket_config(&bucket).await?))
}

async fn silo_create_bucket(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBucketReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_bucket(&req).await?))
}

async fn silo_update_bucket(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<UpdateBucketReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.update_bucket(&bucket, &req).await?))
}

async fn silo_delete_bucket(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "silo")?;
    Ok(Json(state.backend.delete_bucket(&bucket).await?))
}

#[derive(Deserialize)]
struct ListObjectsQuery {
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    token: Option<String>,
}

async fn silo_list_objects(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<ListObjectsQuery>,
) -> BffResult<Json<ObjectListResult>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(
        state
            .backend
            .list_objects(&bucket, &q.prefix, q.token.as_deref())
            .await?,
    ))
}

#[derive(Deserialize)]
struct KeyQuery {
    key: String,
}

async fn silo_object_stat(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Query(q): Query<KeyQuery>,
) -> BffResult<Json<ObjectStat>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.object_stat(&bucket, &q.key).await?))
}

async fn silo_upload_object(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    mut multipart: Multipart,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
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
            .backend
            .upload_object(&bucket, &key, content_type.as_deref(), body)
            .await?,
    ))
}

async fn silo_delete_objects(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<BatchDeleteReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.delete_objects(&bucket, &req).await?))
}

async fn silo_presign(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<PresignReq>,
) -> BffResult<Json<ShareLink>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.presign(&req).await?))
}

async fn silo_put_lifecycle(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(bucket): AxumPath<String>,
    Json(req): Json<LifecyclePutReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(
        state.backend.put_lifecycle(&bucket, &req.rules).await?,
    ))
}

async fn silo_list_keys(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<S3KeySummary>>> {
    let _ = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.list_keys().await?))
}

async fn silo_create_key(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateAccessKeyReq>,
) -> BffResult<Json<CreatedAccessKey>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.create_key(&req).await?))
}

async fn silo_revoke_key(
    State(state): State<Arc<SiloRouteState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.revoke_key(&id).await?))
}

#[derive(Clone)]
struct EphemeralCreds {
    access_key_id: String,
    secret_access_key: String,
    session_token: String,
    expires_at: i64,
}

pub struct SiloBackend {
    http: reqwest::Client,
    control_url: String,
    s3_url: String,
    public_s3_url: String,
    region: String,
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
        Self {
            http,
            control_url: control_url.trim_end_matches('/').to_owned(),
            s3_url: s3_url.trim_end_matches('/').to_owned(),
            public_s3_url: public.trim_end_matches('/').to_owned(),
            region,
            token,
            creds: RwLock::new(None),
            cache,
        }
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
        #[derive(Deserialize)]
        struct CredReply {
            access_key_id: String,
            secret_access_key: String,
            #[serde(default)]
            session_token: String,
            expires_at: i64,
        }
        let url = format!("{}/api/v1/auth/s3-credentials", self.control_url);
        let reply: CredReply = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&serde_json::json!({})),
            &[],
        )
        .await?;
        let creds = EphemeralCreds {
            access_key_id: reply.access_key_id,
            secret_access_key: reply.secret_access_key,
            session_token: reply.session_token,
            expires_at: reply.expires_at,
        };
        *self.creds.write().await = Some(creds.clone());
        Ok(creds)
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
            let used = b.get("used_bytes").and_then(|v| v.as_u64());
            if let Some(u) = used {
                total_used = total_used.saturating_add(u);
            }
            buckets.push(BucketSummary {
                name: b
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                owner_sub: b
                    .get("owner_sub")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                created_at: b.get("created_at").and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_i64().map(halo_core::format::epoch_to_iso))
                        .filter(|s| !s.is_empty())
                }),
                objects: b.get("objects").and_then(|v| v.as_u64()),
                size_bytes: used,
                public_read: b
                    .get("public_read")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                versioning: b
                    .get("versioning")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                quota_bytes: b.get("quota_bytes").and_then(|v| v.as_u64()),
            });
        }
        let ov = SiloOverview {
            cluster: SiloClusterStatus {
                readyz,
                bucket_count: buckets.len(),
                total_used_bytes: total_used,
            },
            buckets,
        };
        self.cache.put_json(KEY, &ov).await;
        Ok(ov)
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
        let lifecycle_rules = match self
            .s3_request(
                Method::GET,
                &format!("/{bucket}"),
                &[("lifecycle", "")],
                Bytes::new(),
                None,
            )
            .await
        {
            Ok((_, body)) => parse_lifecycle_xml(&body).unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        Ok(BucketConfig {
            name: bucket.to_owned(),
            versioning: val
                .get("versioning")
                .and_then(|v| v.as_str())
                .unwrap_or("Disabled")
                .to_owned(),
            public_read: val
                .get("public_read")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            quota_bytes: val.get("quota_bytes").and_then(|v| v.as_u64()),
            used_bytes: val.get("used_bytes").and_then(|v| v.as_u64()).unwrap_or(0),
            objects: val.get("objects").and_then(|v| v.as_u64()).unwrap_or(0),
            encryption: val
                .get("encryption")
                .and_then(|v| v.as_str())
                .unwrap_or("AES256-GCM")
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
        )
        .await?;
        if req.public_read || req.quota_bytes.is_some() {
            let patch = UpdateBucketReq {
                public_read: Some(req.public_read),
                quota_bytes: req.quota_bytes.map(Some),
                versioning: None,
            };
            let _ = self.update_bucket(&req.name, &patch).await;
        }
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("bucket '{}' created", req.name),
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
                r#"<VersioningConfiguration><Status>{status}</Status></VersioningConfiguration>"#
            );
            self.s3_request(
                Method::PUT,
                &format!("/{bucket}"),
                &[("versioning", "")],
                Bytes::from(xml),
                Some("application/xml"),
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

    pub async fn delete_bucket(&self, bucket: &str) -> BffResult<ActionResult> {
        if !validate_bucket(bucket) {
            return Err(BffError::bad_request("invalid bucket name"));
        }
        self.s3_request(
            Method::DELETE,
            &format!("/{bucket}"),
            &[],
            Bytes::new(),
            None,
        )
        .await?;
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("bucket '{bucket}' deleted"),
            redirect: None,
        })
    }

    pub async fn list_objects(
        &self,
        bucket: &str,
        prefix: &str,
        token: Option<&str>,
    ) -> BffResult<ObjectListResult> {
        if !validate_bucket(bucket) || !validate_s3_prefix(prefix) {
            return Err(BffError::bad_request("invalid bucket or prefix"));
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
            )
            .await?;
        parse_list_objects_xml(bucket, prefix, &body)
    }

    pub async fn object_stat(&self, bucket: &str, key: &str) -> BffResult<ObjectStat> {
        if !validate_bucket(bucket) || !validate_s3_key(key) {
            return Err(BffError::bad_request("invalid bucket or object key"));
        }
        let path = format!("/{bucket}/{}", encode_s3_key_path(key));
        let (headers, _) = self
            .s3_request(Method::HEAD, &path, &[], Bytes::new(), None)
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
        let version_id = headers
            .get("x-amz-version-id")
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
            .s3_request(Method::GET, &path, &[("tagging", "")], Bytes::new(), None)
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
            version_id,
            metadata,
            tags,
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
        self.s3_request(Method::PUT, &path, &[], body, content_type)
            .await?;
        self.cache.invalidate("silo:overview").await;
        Ok(ActionResult {
            ok: true,
            message: format!("uploaded {bucket}/{key}"),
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
        let xml = serialize_delete_objects_xml(&req.keys)?;
        self.s3_request(
            Method::POST,
            &format!("/{bucket}"),
            &[("delete", "")],
            Bytes::from(xml),
            Some("application/xml"),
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
        let creds = self.s3_creds(false).await?;
        let now = unix_now();
        let remaining = (creds.expires_at - now).max(1) as u64;
        let ttl = req.ttl_seconds.clamp(1, remaining.min(7 * 86400));
        let url = build_presigned_url(
            &self.public_s3_url,
            &self.region,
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
        let xml = serialize_lifecycle_xml(rules)?;
        self.s3_request(
            Method::PUT,
            &format!("/{bucket}"),
            &[("lifecycle", "")],
            Bytes::from(xml),
            Some("application/xml"),
        )
        .await?;
        Ok(ActionResult {
            ok: true,
            message: format!("saved {} lifecycle rule(s)", rules.len()),
            redirect: None,
        })
    }

    pub async fn list_keys(&self) -> BffResult<Vec<S3KeySummary>> {
        let url = format!("{}/api/v1/keys", self.control_url);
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
            out.push(S3KeySummary {
                access_key_id: k
                    .get("access_key_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                owner_sub: k
                    .get("owner_sub")
                    .or_else(|| k.get("subject"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                name: k
                    .get("name")
                    .or_else(|| k.get("description"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                revoked: k.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false),
                ephemeral: k
                    .get("ephemeral")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                scopes,
                created_at: k.get("created_at").and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_i64().map(halo_core::format::epoch_to_iso))
                        .filter(|s| !s.is_empty())
                }),
                last_used_at: k.get("last_used_at").and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_i64().map(halo_core::format::epoch_to_iso))
                        .filter(|s| !s.is_empty())
                }),
                expires_at: k.get("expires_at").and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_i64().map(halo_core::format::epoch_to_iso))
                        .filter(|s| !s.is_empty())
                }),
            });
        }
        Ok(out)
    }

    pub async fn create_key(&self, req: &CreateAccessKeyReq) -> BffResult<CreatedAccessKey> {
        let url = format!("{}/api/v1/keys", self.control_url);
        let body = serde_json::json!({
            "name": req.name,
            "scopes": req.scopes,
            "ttl_seconds": req.ttl_seconds,
        });
        let val: serde_json::Value = send_json_with_token(
            &self.http,
            &self.token,
            Method::POST,
            &url,
            Some(&body),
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
            name: req.name.clone(),
            expires_at: val.get("expires_at").and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(halo_core::format::epoch_to_iso))
                    .filter(|s| !s.is_empty())
            }),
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
            message: format!("access key {access_key_id} revoked"),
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
    ) -> BffResult<(reqwest::header::HeaderMap, String)> {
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

            let mut headers_map: BTreeMap<&str, String> = BTreeMap::new();
            headers_map.insert("host", host.clone());
            headers_map.insert("x-amz-content-sha256", payload_hash.clone());
            headers_map.insert("x-amz-date", amz_date.clone());
            if !creds.session_token.is_empty() {
                headers_map.insert("x-amz-security-token", creds.session_token.clone());
            }

            let canonical_headers: String = headers_map
                .iter()
                .map(|(k, v)| format!("{k}:{v}\n"))
                .collect();
            let signed_headers: String = headers_map.keys().copied().collect::<Vec<_>>().join(";");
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
            let text = res.text().await.unwrap_or_default();
            if (status == reqwest::StatusCode::FORBIDDEN
                || status == reqwest::StatusCode::UNAUTHORIZED)
                && attempt == 0
            {
                continue;
            }
            if !status.is_success() {
                return Err(BffError::from_upstream_response(status, &text));
            }
            return Ok((resp_headers, text));
        }
        Err(BffError::forbidden("S3 rejected request"))
    }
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

/// Parses S3 `ListObjectsV2` XML response using `quick-xml`.
pub fn parse_list_objects_xml(
    bucket: &str,
    prefix: &str,
    xml: &str,
) -> BffResult<ObjectListResult> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut entries = Vec::new();
    let mut is_truncated = false;
    let mut next_token = None;
    let mut in_contents = false;
    let mut in_common_prefix = false;
    let mut cur_tag = String::new();
    let mut cur_obj = ObjectEntry::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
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
                let text = e.decode().map(|c| c.into_owned()).unwrap_or_default();
                if in_contents {
                    match cur_tag.as_str() {
                        "Key" => {
                            cur_obj.name = text.strip_prefix(prefix).unwrap_or(&text).to_owned();
                            cur_obj.key = text;
                        }
                        "Size" => cur_obj.size_bytes = text.parse().unwrap_or(0),
                        "LastModified" => cur_obj.last_modified = Some(text),
                        "ETag" => cur_obj.etag = Some(text.trim_matches('"').to_owned()),
                        _ => {}
                    }
                } else if in_common_prefix && cur_tag == "Prefix" {
                    let name = text.strip_prefix(prefix).unwrap_or(&text).to_owned();
                    entries.push(ObjectEntry {
                        key: text,
                        name,
                        is_dir: true,
                        ..Default::default()
                    });
                } else if cur_tag == "IsTruncated" {
                    is_truncated = text.eq_ignore_ascii_case("true");
                } else if cur_tag == "NextContinuationToken" && !text.is_empty() {
                    next_token = Some(text);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Contents" {
                    in_contents = false;
                    if !cur_obj.key.is_empty() {
                        entries.push(std::mem::take(&mut cur_obj));
                    }
                } else if name == "CommonPrefixes" {
                    in_common_prefix = false;
                }
                cur_tag.clear();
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

pub fn parse_tags_xml(xml: &str) -> BffResult<BTreeMap<String, String>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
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
                    key = text;
                } else if cur_tag == "Value" {
                    val = text;
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "Tag" && !key.is_empty() {
                    out.insert(std::mem::take(&mut key), std::mem::take(&mut val));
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

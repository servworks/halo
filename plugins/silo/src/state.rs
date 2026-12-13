//! Renderer-agnostic state store for the `silo` S3 object storage app.

use crate::protocol::{
    BatchDeleteReq, BucketConfig, BucketSummary, CreateAccessKeyReq, CreateBucketReq,
    CreatedAccessKey, LifecyclePutReq, ObjectListResult, ObjectStat, PresignReq, S3KeySummary,
    ShareLink, SiloOverview, UpdateBucketReq,
};
use halo_core::{
    HaloTransport, HaloTransportExt,
    format::{validate_bucket, validate_s3_key, validate_s3_prefix},
};
use halo_protocol::{ActionResult, UiError, routes::encode_segment};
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

    pub async fn load_overview<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        self.overview = LoadState::Loading;
        match transport.get_json("/bff/v1/silo/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    pub async fn open_bucket<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
    ) {
        self.open_bucket_with_token(transport, bucket, prefix, None)
            .await;
    }

    pub async fn open_bucket_with_token<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
        token: Option<String>,
    ) {
        if !validate_bucket(&bucket) || !validate_s3_prefix(&prefix) {
            self.objects = LoadState::Error(UiError::bad_request("invalid bucket or prefix"));
            return;
        }
        self.active_bucket = Some(bucket.clone());
        self.active_prefix = prefix.clone();
        self.selected_keys.clear();
        self.objects = LoadState::Loading;
        self.bucket_config = LoadState::Loading;

        let mut list_path = format!(
            "/bff/v1/silo/buckets/{}/objects?prefix={}",
            encode_segment(&bucket),
            encode_segment(&prefix)
        );
        if let Some(t) = token.filter(|s| !s.is_empty()) {
            list_path.push_str("&token=");
            list_path.push_str(&encode_segment(&t));
        }
        match transport.get_json(&list_path).await {
            Ok(list) => self.objects = LoadState::Ready(list),
            Err(err) => self.objects = LoadState::Error(err),
        }

        let cfg_path = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
        match transport.get_json(&cfg_path).await {
            Ok(cfg) => self.bucket_config = LoadState::Ready(cfg),
            Err(err) => self.bucket_config = LoadState::Error(err),
        }
    }

    pub async fn load_object_stat<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        key: String,
    ) -> Result<ObjectStat, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_key(&key) {
            return Err(UiError::bad_request("invalid bucket or object key"));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/object?key={}",
            encode_segment(&bucket),
            encode_segment(&key)
        );
        let stat: ObjectStat = transport.get_json(&path).await?;
        self.object_stat = Some(stat.clone());
        Ok(stat)
    }

    pub async fn create_bucket<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: CreateBucketReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&req.name) {
            return Err(UiError::bad_request("invalid S3 bucket name"));
        }
        let res: ActionResult = transport.post_json("/bff/v1/silo/buckets", &req).await?;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn update_bucket<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: UpdateBucketReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let path = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
        let res: ActionResult = transport.patch_json(&path, &req).await?;
        self.open_bucket(transport, bucket, self.active_prefix.clone())
            .await;
        Ok(res)
    }

    pub async fn delete_bucket<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let path = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
        let res: ActionResult = transport.delete_json(&path).await?;
        if self.active_bucket.as_deref() == Some(bucket.as_str()) {
            self.active_bucket = None;
            self.objects = LoadState::Idle;
            self.bucket_config = LoadState::Idle;
        }
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn upload_object<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        key: String,
        bytes: Vec<u8>,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_key(&key) {
            return Err(UiError::bad_request("invalid bucket or object key"));
        }
        let path = format!("/bff/v1/silo/buckets/{}/upload", encode_segment(&bucket));
        let val = transport
            .upload_multipart(
                &path,
                vec![("key".to_owned(), key.clone())],
                "file",
                &key,
                bytes,
            )
            .await?;
        let res: ActionResult =
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))?;
        self.open_bucket(transport, bucket, self.active_prefix.clone())
            .await;
        Ok(res)
    }

    pub async fn presign<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: PresignReq,
    ) -> Result<ShareLink, UiError> {
        if !validate_bucket(&req.bucket) || !validate_s3_key(&req.key) {
            return Err(UiError::bad_request("invalid bucket or object key"));
        }
        if req.ttl_seconds == 0 || req.ttl_seconds > 7 * 86400 {
            return Err(UiError::bad_request("share TTL must be between 1s and 7d"));
        }
        let link: ShareLink = transport.post_json("/bff/v1/silo/presign", &req).await?;
        self.share_link = Some(link.clone());
        Ok(link)
    }

    pub async fn delete_selected<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
    ) -> Result<ActionResult, UiError> {
        let Some(bucket) = self.active_bucket.clone() else {
            return Err(UiError::bad_request("no bucket selected"));
        };
        let keys: Vec<String> = self.selected_keys.iter().cloned().collect();
        if keys.is_empty() {
            return Err(UiError::bad_request("no objects selected"));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/objects/delete",
            encode_segment(&bucket)
        );
        let res: ActionResult = transport.post_json(&path, &BatchDeleteReq { keys }).await?;
        self.selected_keys.clear();
        self.open_bucket(transport, bucket, self.active_prefix.clone())
            .await;
        Ok(res)
    }

    pub async fn save_lifecycle<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: LifecyclePutReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let path = format!("/bff/v1/silo/buckets/{}/lifecycle", encode_segment(&bucket));
        let res: ActionResult = transport.put_json(&path, &req).await?;
        self.open_bucket(transport, bucket, self.active_prefix.clone())
            .await;
        Ok(res)
    }

    pub async fn load_keys<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        self.keys = LoadState::Loading;
        match transport.get_json("/bff/v1/silo/keys").await {
            Ok(list) => self.keys = LoadState::Ready(list),
            Err(err) => self.keys = LoadState::Error(err),
        }
    }

    pub async fn create_key<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: CreateAccessKeyReq,
    ) -> Result<CreatedAccessKey, UiError> {
        if req.name.trim().is_empty() {
            return Err(UiError::bad_request("key name is required"));
        }
        let created: CreatedAccessKey = transport.post_json("/bff/v1/silo/keys", &req).await?;
        self.last_created_key = Some(created.clone());
        self.load_keys(transport).await;
        Ok(created)
    }

    pub async fn revoke_key<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        access_key_id: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/silo/keys/{}", encode_segment(&access_key_id));
        let res: ActionResult = transport.delete_json(&path).await?;
        self.load_keys(transport).await;
        Ok(res)
    }
}

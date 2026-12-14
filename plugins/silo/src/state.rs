//! Renderer-agnostic state store for the `silo` S3 object storage app.

use crate::protocol::{
    BatchDeleteReq, BucketConfig, BucketSummary, ClusterInfo, CopyObjectReq, CreateAccessKeyReq,
    CreateBucketReq, CreateFolderReq, CreatedAccessKey, LifecyclePutReq, ObjectEntry,
    ObjectListResult, ObjectStat, ObjectTagsReq, PresignReq, S3KeySummary, ShareLink, SiloOverview,
    UpdateBucketReq,
};
use halo_core::{
    HaloTransport, HaloTransportExt,
    format::{validate_bucket, validate_s3_key, validate_s3_prefix},
};
use halo_protocol::{ActionResult, UiError, routes::encode_segment};
use std::collections::BTreeSet;

pub const MAX_PREVIEW_TEXT_BYTES: u64 = 256 * 1024;
pub const MAX_PREVIEW_TEXT_CHARS: usize = 65_536;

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

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BucketTab {
    #[default]
    Objects,
    Settings,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClusterTab {
    #[default]
    Overview,
    Servers,
    Disks,
    Ops,
}

#[derive(Debug, Clone, Default)]
pub struct SiloStore {
    pub overview: LoadState<SiloOverview>,
    pub bucket_filter: String,
    pub active_bucket: Option<String>,
    pub active_bucket_tab: BucketTab,
    pub active_prefix: String,
    pub show_versions: bool,
    pub object_filter: String,
    pub bucket_config: LoadState<BucketConfig>,
    pub objects: LoadState<ObjectListResult>,
    pub selected_keys: BTreeSet<String>,
    pub active_object: Option<String>,
    pub active_object_version: Option<String>,
    pub object_stat: LoadState<ObjectStat>,
    pub object_preview_text: Option<String>,
    pub share_link: Option<ShareLink>,
    pub cluster: LoadState<ClusterInfo>,
    pub cluster_tab: ClusterTab,
    pub keys: LoadState<Vec<S3KeySummary>>,
    pub last_created_key: Option<CreatedAccessKey>,
    pub show_revoked_keys: bool,
    pub show_ephemeral_keys: bool,
}

pub fn is_previewable_text(content_type: &str, key: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    if ct.starts_with("text/") || ct.contains("json") || ct.contains("xml") || ct.contains("yaml") {
        return true;
    }
    let lower = key.to_ascii_lowercase();
    [
        ".txt", ".md", ".json", ".yaml", ".yml", ".toml", ".nix", ".lua", ".ts", ".js", ".py",
        ".rs", ".sh", ".log", ".csv", ".ini",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

pub fn is_previewable_image(content_type: &str, key: &str) -> bool {
    if content_type.to_ascii_lowercase().starts_with("image/") {
        return true;
    }
    let lower = key.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub fn object_raw_url(bucket: &str, key: &str, version_id: Option<&str>) -> String {
    let mut url = format!(
        "/bff/v1/silo/buckets/{}/raw?key={}",
        encode_segment(bucket),
        encode_segment(key)
    );
    if let Some(vid) = version_id.filter(|s| !s.is_empty()) {
        url.push_str("&version_id=");
        url.push_str(&encode_segment(vid));
    }
    url
}

pub fn object_download_url(bucket: &str, key: &str, version_id: Option<&str>) -> String {
    let mut url = format!(
        "/bff/v1/silo/buckets/{}/download?key={}",
        encode_segment(bucket),
        encode_segment(key)
    );
    if let Some(vid) = version_id.filter(|s| !s.is_empty()) {
        url.push_str("&version_id=");
        url.push_str(&encode_segment(vid));
    }
    url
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

    pub fn filtered_objects(&self) -> Vec<&ObjectEntry> {
        let Some(list) = self.objects.data() else {
            return Vec::new();
        };
        let q = self.object_filter.trim().to_ascii_lowercase();
        list.entries
            .iter()
            .filter(|e| q.is_empty() || e.name.to_ascii_lowercase().contains(&q))
            .collect()
    }

    pub fn visible_keys(&self) -> Vec<&S3KeySummary> {
        let Some(list) = self.keys.data() else {
            return Vec::new();
        };
        list.iter()
            .filter(|k| {
                (self.show_revoked_keys || !k.revoked) && (self.show_ephemeral_keys || !k.ephemeral)
            })
            .collect()
    }

    pub async fn load_overview<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.overview.is_ready() {
            self.overview = LoadState::Loading;
        }
        match transport.get_json("/bff/v1/silo/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
        }
    }

    pub async fn load_cluster<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.cluster.is_ready() {
            self.cluster = LoadState::Loading;
        }
        match transport.get_json("/bff/v1/silo/cluster").await {
            Ok(info) => self.cluster = LoadState::Ready(info),
            Err(err) => self.cluster = LoadState::Error(err),
        }
    }

    pub async fn open_bucket<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
    ) {
        let versions = self.show_versions;
        self.open_bucket_with_options(transport, bucket, prefix, versions, None, false)
            .await;
    }

    pub async fn open_bucket_with_options<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
        versions: bool,
        token: Option<String>,
        append: bool,
    ) {
        if !validate_bucket(&bucket) || !validate_s3_prefix(&prefix) {
            self.objects = LoadState::Error(UiError::bad_request("invalid bucket or prefix"));
            return;
        }
        let same_view = self.active_bucket.as_deref() == Some(bucket.as_str())
            && self.active_prefix == prefix
            && self.show_versions == versions;
        self.active_bucket = Some(bucket.clone());
        self.active_bucket_tab = BucketTab::Objects;
        self.active_prefix = prefix.clone();
        self.show_versions = versions;
        self.active_object = None;
        self.active_object_version = None;
        self.share_link = None;
        if !same_view {
            self.selected_keys.clear();
            self.object_filter.clear();
        }
        if !append && (!same_view || !self.objects.is_ready()) {
            self.objects = LoadState::Loading;
        }

        let mut list_path = format!(
            "/bff/v1/silo/buckets/{}/objects?prefix={}",
            encode_segment(&bucket),
            encode_segment(&prefix)
        );
        if versions {
            list_path.push_str("&versions=1");
        }
        if let Some(t) = token.filter(|s| !s.is_empty()) {
            list_path.push_str("&token=");
            list_path.push_str(&encode_segment(&t));
        }
        match transport.get_json::<ObjectListResult>(&list_path).await {
            Ok(mut list) => {
                if append
                    && let LoadState::Ready(existing) = &self.objects
                    && existing.bucket == list.bucket
                    && existing.prefix == list.prefix
                    && existing.versions == list.versions
                {
                    let mut merged = existing.entries.clone();
                    merged.append(&mut list.entries);
                    list.entries = merged;
                }
                self.objects = LoadState::Ready(list);
            }
            Err(err) => {
                if !append {
                    self.objects = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn load_bucket_config<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
    ) {
        if !validate_bucket(&bucket) {
            self.bucket_config = LoadState::Error(UiError::bad_request("invalid bucket name"));
            return;
        }
        let same = self.bucket_config.data().is_some_and(|c| c.name == bucket);
        if !same {
            self.bucket_config = LoadState::Loading;
        }
        let cfg_path = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
        match transport.get_json(&cfg_path).await {
            Ok(cfg) => self.bucket_config = LoadState::Ready(cfg),
            Err(err) => self.bucket_config = LoadState::Error(err),
        }
    }

    pub async fn open_object<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        key: String,
        version_id: Option<String>,
    ) -> Result<ObjectStat, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_key(&key) {
            let err = UiError::bad_request("invalid bucket or object key");
            self.object_stat = LoadState::Error(err.clone());
            return Err(err);
        }
        let same = self.active_bucket.as_deref() == Some(bucket.as_str())
            && self.active_object.as_deref() == Some(key.as_str())
            && self.active_object_version == version_id;
        self.active_bucket = Some(bucket.clone());
        self.active_object = Some(key.clone());
        self.active_object_version = version_id.clone();
        if !same {
            self.share_link = None;
            self.object_preview_text = None;
            self.object_stat = LoadState::Loading;
        }
        let mut path = format!(
            "/bff/v1/silo/buckets/{}/object?key={}",
            encode_segment(&bucket),
            encode_segment(&key)
        );
        if let Some(ref vid) = version_id
            && !vid.is_empty()
        {
            path.push_str("&version_id=");
            path.push_str(&encode_segment(vid));
        }
        match transport.get_json::<ObjectStat>(&path).await {
            Ok(stat) => {
                if is_previewable_text(&stat.content_type, &stat.key)
                    && stat.size_bytes <= MAX_PREVIEW_TEXT_BYTES
                {
                    let raw = object_raw_url(&bucket, &key, version_id.as_deref());
                    if let Ok(text) = transport.request_text("GET", &raw, None).await {
                        let clipped: String = text.chars().take(MAX_PREVIEW_TEXT_CHARS).collect();
                        self.object_preview_text = Some(clipped);
                    }
                } else {
                    self.object_preview_text = None;
                }
                self.object_stat = LoadState::Ready(stat.clone());
                Ok(stat)
            }
            Err(err) => {
                self.object_stat = LoadState::Error(err.clone());
                Err(err)
            }
        }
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
        self.load_bucket_config(transport, bucket).await;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn delete_bucket<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        force: bool,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let mut path = format!("/bff/v1/silo/buckets/{}", encode_segment(&bucket));
        if force {
            path.push_str("?force=1");
        }
        let res: ActionResult = transport.delete_json(&path).await?;
        if self.active_bucket.as_deref() == Some(bucket.as_str()) {
            self.active_bucket = None;
            self.active_object = None;
            self.active_object_version = None;
            self.objects = LoadState::Idle;
            self.bucket_config = LoadState::Idle;
            self.object_stat = LoadState::Idle;
        }
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn upload_object<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
        key: String,
        filename: String,
        bytes: Vec<u8>,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_prefix(&prefix) {
            return Err(UiError::bad_request("invalid bucket or prefix"));
        }
        let raw_name = if !key.trim().is_empty() {
            key.trim().to_owned()
        } else {
            filename.trim().to_owned()
        };
        let norm_prefix = if prefix.is_empty() || prefix.ends_with('/') {
            prefix.clone()
        } else {
            format!("{prefix}/")
        };
        let full_key = if raw_name.starts_with(&norm_prefix) {
            raw_name
        } else {
            format!("{norm_prefix}{raw_name}")
        };
        if !validate_s3_key(&full_key) {
            return Err(UiError::bad_request("invalid object key"));
        }
        let path = format!("/bff/v1/silo/buckets/{}/upload", encode_segment(&bucket));
        let val = transport
            .upload_multipart(
                &path,
                vec![("key".to_owned(), full_key.clone())],
                "file",
                &filename,
                bytes,
            )
            .await?;
        let res: ActionResult =
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))?;
        self.open_bucket_with_options(
            transport,
            bucket,
            self.active_prefix.clone(),
            self.show_versions,
            None,
            false,
        )
        .await;
        Ok(res)
    }

    pub async fn create_folder<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
        folder: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_prefix(&prefix) {
            return Err(UiError::bad_request("invalid bucket or prefix"));
        }
        let clean = folder.trim().trim_matches('/').to_owned();
        if clean.is_empty() {
            return Err(UiError::bad_request("folder name required"));
        }
        let path = format!("/bff/v1/silo/buckets/{}/folder", encode_segment(&bucket));
        let res: ActionResult = transport
            .post_json(
                &path,
                &CreateFolderReq {
                    prefix: prefix.clone(),
                    folder: clean,
                },
            )
            .await?;
        self.open_bucket_with_options(transport, bucket, prefix, self.show_versions, None, false)
            .await;
        Ok(res)
    }

    pub async fn set_object_tags<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: ObjectTagsReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_key(&req.key) {
            return Err(UiError::bad_request("invalid bucket or object key"));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/object/tags",
            encode_segment(&bucket)
        );
        let res: ActionResult = transport.put_json(&path, &req).await?;
        let _ = self
            .open_object(transport, bucket, req.key, req.version_id)
            .await;
        Ok(res)
    }

    pub async fn copy_object<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: CopyObjectReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket)
            || !validate_s3_key(&req.key)
            || !validate_bucket(req.dest_bucket.trim())
            || !validate_s3_key(req.dest_key.trim())
        {
            return Err(UiError::bad_request("invalid copy source or destination"));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/object/copy",
            encode_segment(&bucket)
        );
        let res: ActionResult = transport.post_json(&path, &req).await?;
        let _ = self
            .open_object(
                transport,
                req.dest_bucket.trim().to_owned(),
                req.dest_key.trim().to_owned(),
                None,
            )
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

    pub async fn delete_object<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        key: String,
        recursive: bool,
        version_id: Option<String>,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_key(&key) {
            return Err(UiError::bad_request("invalid bucket or object key"));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/objects/delete",
            encode_segment(&bucket)
        );
        let res: ActionResult = transport
            .post_json(
                &path,
                &BatchDeleteReq {
                    keys: vec![key],
                    recursive,
                    version_id,
                },
            )
            .await?;
        self.open_bucket_with_options(
            transport,
            bucket,
            self.active_prefix.clone(),
            self.show_versions,
            None,
            false,
        )
        .await;
        Ok(res)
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
        let res: ActionResult = transport
            .post_json(
                &path,
                &BatchDeleteReq {
                    keys,
                    recursive: false,
                    version_id: None,
                },
            )
            .await?;
        self.selected_keys.clear();
        self.open_bucket_with_options(
            transport,
            bucket,
            self.active_prefix.clone(),
            self.show_versions,
            None,
            false,
        )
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
        self.load_bucket_config(transport, bucket).await;
        Ok(res)
    }

    pub async fn load_keys<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.keys.is_ready() {
            self.keys = LoadState::Loading;
        }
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
        if let Some(ref sk) = req.secret_key
            && !sk.trim().is_empty()
            && sk.trim().len() < 8
        {
            return Err(UiError::bad_request(
                "secret key must be at least 8 characters",
            ));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::BucketSummary;
    use halo_core::MockHaloTransport;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    fn block_on<F: Future>(mut fut: F) -> F::Output {
        fn noop(_: *const ()) {}
        fn clone(p: *const ()) -> RawWaker {
            RawWaker::new(p, &VTABLE)
        }
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut fut = unsafe { Pin::new_unchecked(&mut fut) };
        loop {
            if let Poll::Ready(val) = fut.as_mut().poll(&mut cx) {
                return val;
            }
        }
    }

    #[test]
    fn preview_heuristics_and_urls() {
        assert!(is_previewable_image("image/png", "photo"));
        assert!(is_previewable_image("application/octet-stream", "logo.svg"));
        assert!(!is_previewable_image("text/plain", "notes.txt"));

        assert!(is_previewable_text("text/plain; charset=utf-8", "blob"));
        assert!(is_previewable_text("application/json", "a.bin"));
        assert!(is_previewable_text(
            "application/octet-stream",
            "Cargo.toml"
        ));
        assert!(!is_previewable_text(
            "application/octet-stream",
            "archive.tar.zst"
        ));

        assert_eq!(
            object_raw_url("media", "dir/a b.png", Some("v1")),
            "/bff/v1/silo/buckets/media/raw?key=dir%2Fa%20b.png&version_id=v1"
        );
        assert_eq!(
            object_download_url("media", "readme.txt", None),
            "/bff/v1/silo/buckets/media/download?key=readme.txt"
        );
    }

    #[test]
    fn visible_keys_filters_revoked_and_ephemeral_by_default() {
        let mut store = SiloStore {
            keys: LoadState::Ready(vec![
                S3KeySummary {
                    access_key_id: "K_ACTIVE".into(),
                    ..Default::default()
                },
                S3KeySummary {
                    access_key_id: "K_REVOKED".into(),
                    revoked: true,
                    revoked_at: Some(1700000000),
                    ..Default::default()
                },
                S3KeySummary {
                    access_key_id: "K_EPH".into(),
                    ephemeral: true,
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        assert_eq!(store.visible_keys().len(), 1);
        assert_eq!(store.visible_keys()[0].access_key_id, "K_ACTIVE");

        store.show_revoked_keys = true;
        assert_eq!(store.visible_keys().len(), 2);

        store.show_ephemeral_keys = true;
        assert_eq!(store.visible_keys().len(), 3);
    }

    #[test]
    fn refresh_preserves_loaded_state_and_pagination_appends() {
        let mock = MockHaloTransport::new();
        mock.push_json(
            "GET",
            "/bff/v1/silo/overview",
            &SiloOverview {
                buckets: vec![BucketSummary {
                    name: "media".into(),
                    owner_sub: None,
                    created_at: None,
                    objects: Some(2),
                    size_bytes: Some(128),
                    public_read: false,
                    anonymous: Some("none".into()),
                    versioning: Some("Enabled".into()),
                    quota_bytes: None,
                }],
                cluster: Default::default(),
                public_s3_url: "https://silo.bresilla.com".into(),
            },
        );

        let mut store = SiloStore::default();
        block_on(store.load_overview(&mock));
        assert!(store.overview.is_ready());

        mock.push_json(
            "GET",
            "/bff/v1/silo/buckets/media/objects?prefix=",
            &ObjectListResult {
                bucket: "media".into(),
                prefix: String::new(),
                entries: vec![ObjectEntry {
                    key: "a.txt".into(),
                    name: "a.txt".into(),
                    ..Default::default()
                }],
                next_continuation_token: Some("tok2".into()),
                is_truncated: true,
                versions: false,
            },
        );
        mock.push_json(
            "GET",
            "/bff/v1/silo/buckets/media/objects?prefix=&token=tok2",
            &ObjectListResult {
                bucket: "media".into(),
                prefix: String::new(),
                entries: vec![ObjectEntry {
                    key: "b.txt".into(),
                    name: "b.txt".into(),
                    ..Default::default()
                }],
                next_continuation_token: None,
                is_truncated: false,
                versions: false,
            },
        );

        block_on(store.open_bucket_with_options(
            &mock,
            "media".into(),
            String::new(),
            false,
            None,
            false,
        ));
        assert_eq!(store.objects.data().unwrap().entries.len(), 1);

        block_on(store.open_bucket_with_options(
            &mock,
            "media".into(),
            String::new(),
            false,
            Some("tok2".into()),
            true,
        ));
        let list = store.objects.data().unwrap();
        assert_eq!(list.entries.len(), 2);
        assert!(!list.is_truncated);
    }
}

//! Renderer-agnostic state store for the `silo` S3 object storage app.

use crate::protocol::{
    BatchDeleteReq, BucketConfig, BucketEncryptionPutReq, BucketPolicyPutReq, BucketSummary,
    BucketTagsPutReq, ClusterInfo, CopyObjectReq, CorsPutReq, CreateAccessKeyReq, CreateBucketReq,
    CreateFolderReq, CreatedAccessKey, LifecyclePutReq, MintedStsCredentials, MultipartPartItem,
    MultipartUploadItem, ObjectEntry, ObjectListResult, ObjectMetadataReq, ObjectStat,
    ObjectTagsReq, PresignReq, S3KeySummary, ShareLink, SiloOverview, StsCredentialsReq,
    UpdateBucketReq,
};
use halo_core::{
    HaloTransport, HaloTransportExt,
    format::{validate_bucket, validate_s3_key, validate_s3_prefix},
};
use halo_protocol::{ActionResult, UiError, routes::encode_segment};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_PREVIEW_TEXT_BYTES: u64 = 256 * 1024;
pub const MAX_PREVIEW_TEXT_CHARS: usize = 65_536;
pub const MAX_CSV_PREVIEW_ROWS: usize = 50;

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
    Uploads,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Image,
    Audio,
    Video,
    Pdf,
    Json,
    Csv { delimiter: char },
    Code,
    Text,
    Binary,
}

#[derive(Debug, Clone)]
pub struct SiloStore {
    pub overview: LoadState<SiloOverview>,
    pub bucket_filter: String,
    pub bucket_sort_col: String,
    pub bucket_sort_desc: bool,
    pub active_bucket: Option<String>,
    pub active_bucket_tab: BucketTab,
    pub active_prefix: String,
    pub show_versions: bool,
    pub recursive_search: bool,
    pub object_filter: String,
    pub object_sort_col: String,
    pub object_sort_desc: bool,
    pub bucket_config: LoadState<BucketConfig>,
    pub objects: LoadState<ObjectListResult>,
    pub multipart_uploads: LoadState<Vec<MultipartUploadItem>>,
    pub multipart_parts: BTreeMap<String, LoadState<Vec<MultipartPartItem>>>,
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
    pub last_sts_creds: Option<MintedStsCredentials>,
    pub show_revoked_keys: bool,
}

impl Default for SiloStore {
    fn default() -> Self {
        Self {
            overview: LoadState::Idle,
            bucket_filter: String::new(),
            bucket_sort_col: "name".to_owned(),
            bucket_sort_desc: false,
            active_bucket: None,
            active_bucket_tab: BucketTab::Objects,
            active_prefix: String::new(),
            show_versions: false,
            recursive_search: false,
            object_filter: String::new(),
            object_sort_col: "name".to_owned(),
            object_sort_desc: false,
            bucket_config: LoadState::Idle,
            objects: LoadState::Idle,
            multipart_uploads: LoadState::Idle,
            multipart_parts: BTreeMap::new(),
            selected_keys: BTreeSet::new(),
            active_object: None,
            active_object_version: None,
            object_stat: LoadState::Idle,
            object_preview_text: None,
            share_link: None,
            cluster: LoadState::Idle,
            cluster_tab: ClusterTab::Overview,
            keys: LoadState::Idle,
            last_created_key: None,
            last_sts_creds: None,
            show_revoked_keys: false,
        }
    }
}

pub fn classify_preview(content_type: &str, key: &str) -> PreviewKind {
    let ct = content_type.to_ascii_lowercase();
    let lower = key.to_ascii_lowercase();

    if ct.starts_with("image/")
        || [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"]
            .iter()
            .any(|ext| lower.ends_with(ext))
    {
        return PreviewKind::Image;
    }
    if ct.starts_with("audio/")
        || [".mp3", ".wav", ".ogg", ".oga", ".flac", ".m4a"]
            .iter()
            .any(|ext| lower.ends_with(ext))
    {
        return PreviewKind::Audio;
    }
    if ct.starts_with("video/")
        || [".mp4", ".m4v", ".webm", ".ogv", ".mov"]
            .iter()
            .any(|ext| lower.ends_with(ext))
    {
        return PreviewKind::Video;
    }
    if ct.starts_with("application/pdf") || lower.ends_with(".pdf") {
        return PreviewKind::Pdf;
    }
    if ct.contains("json") || lower.ends_with(".json") {
        return PreviewKind::Json;
    }
    if ct.starts_with("text/csv") || lower.ends_with(".csv") {
        return PreviewKind::Csv { delimiter: ',' };
    }
    if ct.starts_with("text/tab-separated-values") || lower.ends_with(".tsv") {
        return PreviewKind::Csv { delimiter: '\t' };
    }
    if [
        ".nix", ".rs", ".toml", ".yaml", ".yml", ".lua", ".sh", ".js", ".ts", ".py", ".sql",
        ".css", ".xml", ".html", ".ini", ".conf", ".cfg", ".env",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
        || ct.contains("xml")
        || ct.contains("yaml")
    {
        return PreviewKind::Code;
    }
    if ct.starts_with("text/")
        || [".txt", ".md", ".log"]
            .iter()
            .any(|ext| lower.ends_with(ext))
    {
        return PreviewKind::Text;
    }
    PreviewKind::Binary
}

pub fn is_previewable_text(content_type: &str, key: &str) -> bool {
    matches!(
        classify_preview(content_type, key),
        PreviewKind::Json | PreviewKind::Csv { .. } | PreviewKind::Code | PreviewKind::Text
    )
}

pub fn is_previewable_image(content_type: &str, key: &str) -> bool {
    classify_preview(content_type, key) == PreviewKind::Image
}

pub fn pretty_print_json(raw: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

/// Parses CSV/TSV text into up to `max_rows` rows, handling basic double-quoted fields.
pub fn parse_delimited_table(raw: &str, delimiter: char, max_rows: usize) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for line in raw.lines() {
        if rows.len() >= max_rows {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let mut cells = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if in_quotes {
                if ch == '"' {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        cur.push('"');
                    } else {
                        in_quotes = false;
                    }
                } else {
                    cur.push(ch);
                }
            } else if ch == '"' && cur.is_empty() {
                in_quotes = true;
            } else if ch == delimiter {
                cells.push(std::mem::take(&mut cur));
            } else {
                cur.push(ch);
            }
        }
        cells.push(cur);
        rows.push(cells);
    }
    rows
}

/// Formats binary bytes as a classic 16-byte-per-line hex + ASCII dump.
pub fn format_hex_dump(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (row_idx, chunk) in bytes.chunks(16).enumerate() {
        let offset = row_idx * 16;
        out.push_str(&format!("{offset:04x}: "));
        for i in 0..16 {
            if let Some(&b) = chunk.get(i) {
                out.push_str(&format!("{b:02x} "));
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str("| ");
        for &b in chunk {
            if (0x20..=0x7e).contains(&b) {
                out.push(b as char);
            } else {
                out.push('.');
            }
        }
        out.push_str(" |\n");
    }
    out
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
    pub fn endpoint_url(&self) -> String {
        self.overview
            .data()
            .map(|o| o.public_s3_url.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("https://silo.bresilla.com")
            .to_owned()
    }

    pub fn toggle_bucket_sort(&mut self, col: &str) {
        if self.bucket_sort_col == col {
            self.bucket_sort_desc = !self.bucket_sort_desc;
        } else {
            self.bucket_sort_col = col.to_owned();
            self.bucket_sort_desc = col != "name";
        }
    }

    pub fn toggle_object_sort(&mut self, col: &str) {
        if self.object_sort_col == col {
            self.object_sort_desc = !self.object_sort_desc;
        } else {
            self.object_sort_col = col.to_owned();
            self.object_sort_desc = col != "name";
        }
    }

    pub fn filtered_buckets(&self) -> Vec<&BucketSummary> {
        let Some(ov) = self.overview.data() else {
            return Vec::new();
        };
        let q = self.bucket_filter.trim().to_ascii_lowercase();
        let mut out: Vec<&BucketSummary> = ov
            .buckets
            .iter()
            .filter(|b| q.is_empty() || b.name.to_ascii_lowercase().contains(&q))
            .collect();
        out.sort_by(|a, b| {
            let ord = match self.bucket_sort_col.as_str() {
                "size" => a
                    .size_bytes
                    .unwrap_or(0)
                    .cmp(&b.size_bytes.unwrap_or(0))
                    .then_with(|| a.name.cmp(&b.name)),
                "objects" => a
                    .objects
                    .unwrap_or(0)
                    .cmp(&b.objects.unwrap_or(0))
                    .then_with(|| a.name.cmp(&b.name)),
                _ => a.name.cmp(&b.name),
            };
            if self.bucket_sort_desc {
                ord.reverse()
            } else {
                ord
            }
        });
        out
    }

    pub fn filtered_objects(&self) -> Vec<&ObjectEntry> {
        let Some(list) = self.objects.data() else {
            return Vec::new();
        };
        let q = self.object_filter.trim().to_ascii_lowercase();
        let mut out: Vec<&ObjectEntry> = list
            .entries
            .iter()
            .filter(|e| {
                q.is_empty()
                    || e.name.to_ascii_lowercase().contains(&q)
                    || e.key.to_ascii_lowercase().contains(&q)
            })
            .collect();
        out.sort_by(|a, b| {
            // Always keep folders grouped before files.
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                let ord = match self.object_sort_col.as_str() {
                    "size" => a
                        .size_bytes
                        .cmp(&b.size_bytes)
                        .then_with(|| a.name.cmp(&b.name)),
                    "last_modified" => a
                        .last_modified
                        .as_deref()
                        .unwrap_or("")
                        .cmp(b.last_modified.as_deref().unwrap_or(""))
                        .then_with(|| a.name.cmp(&b.name)),
                    _ => a.name.cmp(&b.name),
                };
                if self.object_sort_desc {
                    ord.reverse()
                } else {
                    ord
                }
            })
        });
        out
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
        let recursive = self.recursive_search;
        self.open_bucket_with_options(transport, bucket, prefix, versions, recursive, None, false)
            .await;
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn open_bucket_with_options<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
        versions: bool,
        recursive: bool,
        token: Option<String>,
        append: bool,
    ) {
        if !validate_bucket(&bucket) || !validate_s3_prefix(&prefix) {
            self.objects = LoadState::Error(UiError::bad_request("invalid bucket or prefix"));
            return;
        }
        let same_view = self.active_bucket.as_deref() == Some(bucket.as_str())
            && self.active_prefix == prefix
            && self.show_versions == versions
            && self.recursive_search == recursive;
        self.active_bucket = Some(bucket.clone());
        self.active_bucket_tab = BucketTab::Objects;
        self.active_prefix = prefix.clone();
        self.show_versions = versions;
        self.recursive_search = recursive;
        self.active_object = None;
        self.active_object_version = None;
        self.share_link = None;
        if !same_view {
            self.selected_keys.clear();
            if self.active_bucket.as_deref() != Some(bucket.as_str()) {
                self.object_filter.clear();
            }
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
        } else if recursive {
            list_path.push_str("&recursive=1");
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
                    && existing.recursive == list.recursive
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

    pub async fn load_multipart_uploads<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
    ) {
        if !validate_bucket(&bucket) {
            self.multipart_uploads = LoadState::Error(UiError::bad_request("invalid bucket name"));
            return;
        }
        self.multipart_uploads = LoadState::Loading;
        self.multipart_parts.clear();
        let path = format!("/bff/v1/silo/buckets/{}/uploads", encode_segment(&bucket));
        match transport.get_json(&path).await {
            Ok(list) => self.multipart_uploads = LoadState::Ready(list),
            Err(err) => self.multipart_uploads = LoadState::Error(err),
        }
    }

    pub async fn load_multipart_parts<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        key: String,
        upload_id: String,
    ) {
        self.multipart_parts
            .insert(upload_id.clone(), LoadState::Loading);
        let path = format!(
            "/bff/v1/silo/buckets/{}/uploads/parts?key={}&upload_id={}",
            encode_segment(&bucket),
            encode_segment(&key),
            encode_segment(&upload_id),
        );
        let state = match transport.get_json(&path).await {
            Ok(parts) => LoadState::Ready(parts),
            Err(err) => LoadState::Error(err),
        };
        self.multipart_parts.insert(upload_id, state);
    }

    pub async fn abort_multipart_upload<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        key: String,
        upload_id: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!(
            "/bff/v1/silo/buckets/{}/uploads?key={}&upload_id={}",
            encode_segment(&bucket),
            encode_segment(&key),
            encode_segment(&upload_id),
        );
        let res: ActionResult = transport.delete_json(&path).await?;
        self.load_multipart_uploads(transport, bucket).await;
        Ok(res)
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

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_object_with_headers<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        prefix: String,
        key: String,
        filename: String,
        bytes: Vec<u8>,
        content_type: Option<String>,
        cache_control: Option<String>,
        refresh: bool,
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
        let mut fields = vec![("key".to_owned(), full_key)];
        if let Some(ct) = content_type.filter(|s| !s.trim().is_empty()) {
            fields.push(("content_type".to_owned(), ct.trim().to_owned()));
        }
        if let Some(cc) = cache_control.filter(|s| !s.trim().is_empty()) {
            fields.push(("cache_control".to_owned(), cc.trim().to_owned()));
        }
        let path = format!("/bff/v1/silo/buckets/{}/upload", encode_segment(&bucket));
        let val = transport
            .upload_multipart(&path, fields, "file", &filename, bytes)
            .await?;
        let res: ActionResult =
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))?;
        if refresh {
            self.open_bucket_with_options(
                transport,
                bucket,
                self.active_prefix.clone(),
                self.show_versions,
                self.recursive_search,
                None,
                false,
            )
            .await;
        }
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
        self.upload_object_with_headers(
            transport, bucket, prefix, key, filename, bytes, None, None, true,
        )
        .await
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
        self.open_bucket_with_options(
            transport,
            bucket,
            prefix,
            self.show_versions,
            self.recursive_search,
            None,
            false,
        )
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

    pub async fn update_object_metadata<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: ObjectMetadataReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_key(&req.key) {
            return Err(UiError::bad_request("invalid bucket or object key"));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/object/metadata",
            encode_segment(&bucket)
        );
        let res: ActionResult = transport.put_json(&path, &req).await?;
        let _ = self.open_object(transport, bucket, req.key, None).await;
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

    pub async fn restore_object_version<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        key: String,
        version_id: String,
        stay_in_list: bool,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) || !validate_s3_key(&key) || version_id.trim().is_empty() {
            return Err(UiError::bad_request(
                "invalid bucket, object key, or version",
            ));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/object/copy",
            encode_segment(&bucket)
        );
        let req = CopyObjectReq {
            key: key.clone(),
            dest_bucket: bucket.clone(),
            dest_key: key.clone(),
            move_object: false,
            version_id: Some(version_id),
        };
        let res: ActionResult = transport.post_json(&path, &req).await?;
        if stay_in_list {
            self.open_bucket_with_options(
                transport,
                bucket,
                self.active_prefix.clone(),
                self.show_versions,
                self.recursive_search,
                None,
                false,
            )
            .await;
        } else {
            let _ = self.open_object(transport, bucket, key, None).await;
        }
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
            self.recursive_search,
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
            self.recursive_search,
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

    pub async fn save_cors<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: CorsPutReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let path = format!("/bff/v1/silo/buckets/{}/cors", encode_segment(&bucket));
        let res: ActionResult = transport.put_json(&path, &req).await?;
        self.load_bucket_config(transport, bucket).await;
        Ok(res)
    }

    pub async fn save_bucket_policy<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: BucketPolicyPutReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let path = format!("/bff/v1/silo/buckets/{}/policy", encode_segment(&bucket));
        let res: ActionResult = transport.put_json(&path, &req).await?;
        self.load_bucket_config(transport, bucket).await;
        Ok(res)
    }

    pub async fn save_bucket_encryption<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        enabled: bool,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let path = format!(
            "/bff/v1/silo/buckets/{}/encryption",
            encode_segment(&bucket)
        );
        let res: ActionResult = transport
            .put_json(&path, &BucketEncryptionPutReq { enabled })
            .await?;
        self.load_bucket_config(transport, bucket).await;
        Ok(res)
    }

    pub async fn save_bucket_tags<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        bucket: String,
        req: BucketTagsPutReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_bucket(&bucket) {
            return Err(UiError::bad_request("invalid bucket name"));
        }
        let path = format!("/bff/v1/silo/buckets/{}/tags", encode_segment(&bucket));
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
        if req.name.trim().is_empty() {
            return Err(UiError::bad_request("key name is required"));
        }
        let created: CreatedAccessKey = transport.post_json("/bff/v1/silo/keys", &req).await?;
        self.last_created_key = Some(created.clone());
        self.load_keys(transport).await;
        Ok(created)
    }

    pub async fn mint_sts_credentials<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: StsCredentialsReq,
    ) -> Result<MintedStsCredentials, UiError> {
        let minted: MintedStsCredentials = transport
            .post_json("/bff/v1/silo/sts-credentials", &req)
            .await?;
        self.last_sts_creds = Some(minted.clone());
        Ok(minted)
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
    fn preview_heuristics_hex_dump_and_csv_parser() {
        assert_eq!(classify_preview("image/png", "photo"), PreviewKind::Image);
        assert_eq!(
            classify_preview("application/octet-stream", "logo.svg"),
            PreviewKind::Image
        );
        assert_eq!(
            classify_preview("audio/mpeg", "track.mp3"),
            PreviewKind::Audio
        );
        assert_eq!(
            classify_preview("video/mp4", "clip.mp4"),
            PreviewKind::Video
        );
        assert_eq!(
            classify_preview("application/pdf", "doc.pdf"),
            PreviewKind::Pdf
        );
        assert_eq!(
            classify_preview("application/json", "a.bin"),
            PreviewKind::Json
        );
        assert_eq!(
            classify_preview("text/csv", "data.csv"),
            PreviewKind::Csv { delimiter: ',' }
        );
        assert_eq!(
            classify_preview("application/octet-stream", "flake.nix"),
            PreviewKind::Code
        );
        assert_eq!(
            classify_preview("application/octet-stream", "archive.tar.zst"),
            PreviewKind::Binary
        );

        let hex = format_hex_dump(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
        assert!(hex.starts_with("0000: 89 50 4e 47 0d 0a 1a 0a "));
        assert!(hex.contains("| .PNG.... |"));

        let rows = parse_delimited_table("name,role\n\"Alice, B\",admin\nBob,user", ',', 10);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], vec!["Alice, B", "admin"]);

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
    fn visible_keys_filters_revoked_by_default() {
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
            ]),
            ..Default::default()
        };
        assert_eq!(store.visible_keys().len(), 1);
        assert_eq!(store.visible_keys()[0].access_key_id, "K_ACTIVE");

        store.show_revoked_keys = true;
        assert_eq!(store.visible_keys().len(), 2);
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
                recursive: false,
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
                recursive: false,
            },
        );

        block_on(store.open_bucket(&mock, "media".into(), String::new()));
        assert_eq!(store.objects.data().unwrap().entries.len(), 1);
        block_on(store.open_bucket_with_options(
            &mock,
            "media".into(),
            String::new(),
            false,
            false,
            Some("tok2".into()),
            true,
        ));
        assert_eq!(store.objects.data().unwrap().entries.len(), 2);
    }
}

//! Renderer-agnostic state store for the `bank` binary cache, pins, tokens, and maintenance app.

use crate::protocol::{
    ArtifactEntry, BankOverview, BankSshKeyItem, BulkDeletePathsReq, BulkDeletePinsReq,
    CacheConfigInfo, CacheSummary, CacheUpstreamItem, CreateBankSshKeyReq, CreateBankTokenReq,
    CreateCacheReq, CreateUpstreamReq, CreatedBankToken, GcRunEntry, GlobalPathHit, IssuedToken,
    LfsCacheListing, OciCacheListing, OciManifestInspect, PatchArtifactReq, PathListResult,
    PinTokenStatus, PrewarmUpstreamReq, PrunePreviewResult, PutPinReq, PutReleaseRefReq,
    ReleaseRepoView, RevokeJtiReq, RotateBankTokenReq, StorePathDetail, UpdateCacheReq,
    UpdateUpstreamReq,
};
use halo_core::{
    HaloTransport, HaloTransportExt,
    format::{validate_cache_name, validate_pin_name, validate_slug, validate_store_path},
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

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
}

pub fn validate_validity(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 24 {
        return false;
    }
    let has_digit = s.bytes().any(|b| b.is_ascii_digit());
    let has_alpha = s.bytes().any(|b| b.is_ascii_alphabetic());
    has_digit && has_alpha && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ')
}

#[derive(Debug, Clone, Default)]
pub struct BankStore {
    pub overview: LoadState<BankOverview>,
    pub active_cache: Option<String>,
    pub path_state_filter: Option<String>,
    pub path_system_filter: Option<String>,
    pub path_query: String,
    pub path_page: usize,
    pub paths: LoadState<PathListResult>,
    pub path_detail: LoadState<StorePathDetail>,
    pub cache_config: LoadState<CacheConfigInfo>,
    pub oci_listing: LoadState<OciCacheListing>,
    pub oci_inspect: LoadState<OciManifestInspect>,
    pub cache_artifacts: LoadState<Vec<ArtifactEntry>>,
    pub cache_releases: LoadState<Vec<ReleaseRepoView>>,
    pub cache_lfs: LoadState<LfsCacheListing>,
    pub global_search: LoadState<Vec<GlobalPathHit>>,
    pub prune_preview: LoadState<PrunePreviewResult>,
    pub tokens: LoadState<Vec<IssuedToken>>,
    pub last_created_token: Option<CreatedBankToken>,
    pub pin_token: LoadState<PinTokenStatus>,
    pub ssh_keys: LoadState<Vec<BankSshKeyItem>>,
    pub deleted_caches: LoadState<Vec<CacheSummary>>,
    pub nar_ls: LoadState<serde_json::Value>,
    pub upstreams: LoadState<Vec<CacheUpstreamItem>>,
    pub gc_runs: LoadState<Vec<GcRunEntry>>,
    pub gc_preview: LoadState<GcRunEntry>,
}

impl BankStore {
    pub async fn load_overview<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.overview.is_ready() {
            self.overview = LoadState::Loading;
        }
        match transport.get_json("/bff/v1/bank/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => {
                if !self.overview.is_ready() {
                    self.overview = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn refresh<T: HaloTransport + ?Sized>(&mut self, transport: &T, is_admin: bool) {
        if let Ok(ov) = transport.get_json("/bff/v1/bank/overview").await {
            self.overview = LoadState::Ready(ov);
        }
        if is_admin {
            if let Ok(list) = transport.get_json("/bff/v1/bank/tokens").await {
                self.tokens = LoadState::Ready(list);
            }
            if !self.pin_token.is_ready()
                && let Ok(status) = transport.get_json("/bff/v1/bank/pin-token").await
            {
                self.pin_token = LoadState::Ready(status);
            }
        }
        if let Some(cache) = self.active_cache.clone()
            && self.paths.is_ready()
        {
            let page = self.path_page.max(1);
            self.load_paths(transport, cache, page).await;
        }
    }

    pub async fn load_paths<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        page: usize,
    ) {
        if !validate_cache_name(&cache) {
            self.paths = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        let same_cache = self.active_cache.as_deref() == Some(cache.as_str());
        self.active_cache = Some(cache.clone());
        self.path_page = page.max(1);
        if !same_cache || !self.paths.is_ready() {
            self.paths = LoadState::Loading;
        }

        let mut path = format!(
            "/bff/v1/bank/caches/{}/paths?page={}",
            encode_segment(&cache),
            self.path_page
        );
        if let Some(ref st) = self.path_state_filter
            && !st.is_empty()
            && st != "all"
        {
            path.push_str("&state=");
            path.push_str(&encode_segment(st));
        }
        if let Some(ref sys) = self.path_system_filter
            && !sys.is_empty()
        {
            path.push_str("&system=");
            path.push_str(&encode_segment(sys));
        }
        let q = self.path_query.trim();
        if !q.is_empty() {
            path.push_str("&q=");
            path.push_str(&encode_segment(q));
        }

        match transport.get_json(&path).await {
            Ok(res) => self.paths = LoadState::Ready(res),
            Err(err) => self.paths = LoadState::Error(err),
        }
    }

    pub fn reset_path_filters(&mut self) {
        self.path_state_filter = None;
        self.path_system_filter = None;
        self.path_query.clear();
        self.path_page = 1;
    }

    pub fn reset_cache_substates(&mut self) {
        self.cache_config = LoadState::Idle;
        self.oci_listing = LoadState::Idle;
        self.oci_inspect = LoadState::Idle;
        self.cache_artifacts = LoadState::Idle;
        self.cache_releases = LoadState::Idle;
        self.cache_lfs = LoadState::Idle;
        self.path_detail = LoadState::Idle;
        self.nar_ls = LoadState::Idle;
        self.upstreams = LoadState::Idle;
    }

    pub async fn load_path_detail<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        store_path: String,
    ) {
        if !validate_cache_name(&cache) || !validate_store_path(&store_path) {
            self.path_detail =
                LoadState::Error(UiError::bad_request("invalid cache or store path"));
            return;
        }
        self.path_detail = LoadState::Loading;
        let url = format!(
            "/bff/v1/bank/caches/{}/path-detail?path={}",
            encode_segment(&cache),
            encode_segment(&store_path)
        );
        match transport.get_json(&url).await {
            Ok(detail) => self.path_detail = LoadState::Ready(detail),
            Err(err) => self.path_detail = LoadState::Error(err),
        }
    }

    pub async fn search_global_paths<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        query: String,
    ) {
        let q = query.trim();
        if q.is_empty() {
            self.global_search = LoadState::Idle;
            return;
        }
        self.global_search = LoadState::Loading;
        let url = format!("/bff/v1/bank/search?q={}", encode_segment(q));
        match transport.get_json(&url).await {
            Ok(hits) => self.global_search = LoadState::Ready(hits),
            Err(err) => self.global_search = LoadState::Error(err),
        }
    }

    pub async fn load_cache_config<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
    ) {
        if !validate_cache_name(&cache) {
            self.cache_config = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.cache_config = LoadState::Loading;
        let url = format!("/bff/v1/bank/caches/{}/config", encode_segment(&cache));
        match transport.get_json(&url).await {
            Ok(cfg) => self.cache_config = LoadState::Ready(cfg),
            Err(err) => self.cache_config = LoadState::Error(err),
        }
    }

    pub async fn create_cache<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: CreateCacheReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&req.name) {
            return Err(UiError::bad_request(
                "cache names are a-z, 0-9 and -, up to 50",
            ));
        }
        let res: ActionResult = transport.post_json("/bff/v1/bank/caches", &req).await?;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn update_cache<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        is_public: bool,
    ) -> Result<ActionResult, UiError> {
        self.configure_cache(
            transport,
            cache,
            UpdateCacheReq {
                is_public: Some(is_public),
                ..UpdateCacheReq::default()
            },
        )
        .await
    }

    pub async fn configure_cache<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        req: UpdateCacheReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let path = format!("/bff/v1/bank/caches/{}", encode_segment(&cache));
        let res: ActionResult = transport.patch_json(&path, &req).await?;
        self.load_overview(transport).await;
        self.load_cache_config(transport, cache).await;
        Ok(res)
    }

    pub async fn delete_cache<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let path = format!("/bff/v1/bank/caches/{}", encode_segment(&cache));
        let res: ActionResult = transport.delete_json(&path).await?;
        if self.active_cache.as_deref() == Some(cache.as_str()) {
            self.active_cache = None;
            self.paths = LoadState::Idle;
            self.reset_cache_substates();
        }
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn delete_path<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        store_path: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) || !validate_store_path(&store_path) {
            return Err(UiError::bad_request("invalid cache or store path"));
        }
        let path = format!(
            "/bff/v1/bank/caches/{}/paths?path={}",
            encode_segment(&cache),
            encode_segment(&store_path)
        );
        let res: ActionResult = transport.delete_json(&path).await?;
        self.load_overview(transport).await;
        if self.active_cache.as_deref() == Some(cache.as_str()) {
            let page = self.path_page.max(1);
            self.load_paths(transport, cache, page).await;
        }
        Ok(res)
    }

    pub async fn bulk_delete_paths<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        paths: Vec<String>,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) || paths.is_empty() {
            return Err(UiError::bad_request("invalid cache or empty selection"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/paths/bulk-delete",
            encode_segment(&cache)
        );
        let res: ActionResult = transport
            .post_json(&url, &BulkDeletePathsReq { paths })
            .await?;
        self.load_overview(transport).await;
        if self.active_cache.as_deref() == Some(cache.as_str()) {
            let page = self.path_page.max(1);
            self.load_paths(transport, cache, page).await;
        }
        Ok(res)
    }

    pub async fn put_pin<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: PutPinReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&req.cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        if !validate_pin_name(&req.name) {
            return Err(UiError::bad_request("invalid pin name"));
        }
        if !validate_store_path(&req.store_path) {
            return Err(UiError::bad_request(
                "store path must be a valid /nix/store/... path",
            ));
        }
        let target_cache = req.cache.clone();
        let res: ActionResult = transport.put_json("/bff/v1/bank/pins", &req).await?;
        self.load_overview(transport).await;
        if self.active_cache.as_deref() == Some(target_cache.as_str()) && self.paths.is_ready() {
            let page = self.path_page.max(1);
            self.load_paths(transport, target_cache, page).await;
        }
        Ok(res)
    }

    pub async fn delete_pin<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: Option<String>,
        name: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_pin_name(&name) {
            return Err(UiError::bad_request("invalid pin name"));
        }
        let path = match cache.as_deref().filter(|c| !c.is_empty()) {
            Some(c) => {
                if !validate_cache_name(c) {
                    return Err(UiError::bad_request("invalid cache name"));
                }
                format!(
                    "/bff/v1/bank/pins/{}/{}",
                    encode_segment(c),
                    encode_segment(&name)
                )
            }
            None => format!("/bff/v1/bank/pins/{}", encode_segment(&name)),
        };
        let res: ActionResult = transport.delete_json(&path).await?;
        self.load_overview(transport).await;
        if let Some(active) = self.active_cache.clone()
            && self.paths.is_ready()
        {
            let page = self.path_page.max(1);
            self.load_paths(transport, active, page).await;
        }
        Ok(res)
    }

    pub async fn bulk_delete_pins<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        names: Vec<String>,
    ) -> Result<ActionResult, UiError> {
        if names.is_empty() {
            return Err(UiError::bad_request("no pins selected"));
        }
        let res: ActionResult = transport
            .post_json(
                "/bff/v1/bank/pins/bulk-delete",
                &BulkDeletePinsReq { names },
            )
            .await?;
        self.load_overview(transport).await;
        if let Some(active) = self.active_cache.clone()
            && self.paths.is_ready()
        {
            let page = self.path_page.max(1);
            self.load_paths(transport, active, page).await;
        }
        Ok(res)
    }

    pub async fn load_oci<T: HaloTransport + ?Sized>(&mut self, transport: &T, cache: String) {
        if !validate_cache_name(&cache) {
            self.oci_listing = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.oci_listing = LoadState::Loading;
        let url = format!("/bff/v1/bank/caches/{}/oci", encode_segment(&cache));
        match transport.get_json(&url).await {
            Ok(data) => self.oci_listing = LoadState::Ready(data),
            Err(err) => self.oci_listing = LoadState::Error(err),
        }
    }

    pub async fn inspect_oci_manifest<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        repo: String,
        reference: String,
    ) {
        if !validate_cache_name(&cache) {
            self.oci_inspect = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.oci_inspect = LoadState::Loading;
        let url = format!(
            "/bff/v1/bank/caches/{}/oci/manifest?repo={}&ref={}",
            encode_segment(&cache),
            encode_segment(&repo),
            encode_segment(&reference)
        );
        match transport.get_json(&url).await {
            Ok(data) => self.oci_inspect = LoadState::Ready(data),
            Err(err) => self.oci_inspect = LoadState::Error(err),
        }
    }

    pub async fn delete_oci_manifest<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        repo: String,
        reference: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/oci/manifest?repo={}&ref={}",
            encode_segment(&cache),
            encode_segment(&repo),
            encode_segment(&reference)
        );
        let res: ActionResult = transport.delete_json(&url).await?;
        self.load_oci(transport, cache).await;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn load_cache_artifacts<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        prefix: Option<String>,
        kind: Option<String>,
        platform: Option<String>,
    ) {
        if !validate_cache_name(&cache) {
            self.cache_artifacts = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.cache_artifacts = LoadState::Loading;
        let mut url = format!(
            "/bff/v1/bank/caches/{}/artifacts?limit=200",
            encode_segment(&cache)
        );
        if let Some(p) = prefix.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&prefix=");
            url.push_str(&encode_segment(p));
        }
        if let Some(k) = kind.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&kind=");
            url.push_str(&encode_segment(k));
        }
        if let Some(pl) = platform.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&platform=");
            url.push_str(&encode_segment(pl));
        }
        match transport.get_json(&url).await {
            Ok(list) => self.cache_artifacts = LoadState::Ready(list),
            Err(err) => self.cache_artifacts = LoadState::Error(err),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upload_artifact<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        remote_path: String,
        filename: String,
        bytes: Vec<u8>,
        kind: String,
        platform: String,
        ttl: String,
        immutable: bool,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let target_path = if remote_path.trim().is_empty() {
            filename.clone()
        } else {
            remote_path.trim().trim_start_matches('/').to_owned()
        };
        if target_path.is_empty() {
            return Err(UiError::bad_request("artifact path is required"));
        }
        let mut fields = vec![
            ("path".to_owned(), target_path),
            (
                "immutable".to_owned(),
                if immutable { "true" } else { "false" }.to_owned(),
            ),
        ];
        if !kind.trim().is_empty() {
            fields.push(("kind".to_owned(), kind.trim().to_owned()));
        }
        if !platform.trim().is_empty() {
            fields.push(("platform".to_owned(), platform.trim().to_owned()));
        }
        if !ttl.trim().is_empty() {
            fields.push(("ttl".to_owned(), ttl.trim().to_owned()));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/artifacts/upload",
            encode_segment(&cache)
        );
        let val = transport
            .upload_multipart(&url, fields, "file", &filename, bytes)
            .await?;
        let res: ActionResult =
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))?;
        self.load_cache_artifacts(transport, cache, None, None, None)
            .await;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn delete_artifact<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        artifact_path: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) || artifact_path.trim().is_empty() {
            return Err(UiError::bad_request("invalid cache or artifact path"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/artifacts?path={}",
            encode_segment(&cache),
            encode_segment(artifact_path.trim())
        );
        let res: ActionResult = transport.delete_json(&url).await?;
        self.load_cache_artifacts(transport, cache, None, None, None)
            .await;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn load_cache_releases<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
    ) {
        if !validate_cache_name(&cache) {
            self.cache_releases = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.cache_releases = LoadState::Loading;
        let url = format!("/bff/v1/bank/caches/{}/releases", encode_segment(&cache));
        match transport.get_json(&url).await {
            Ok(list) => self.cache_releases = LoadState::Ready(list),
            Err(err) => self.cache_releases = LoadState::Error(err),
        }
    }

    pub async fn put_release_ref<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        req: PutReleaseRefReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache)
            || req.repo.trim().is_empty()
            || req.channel.trim().is_empty()
            || req.target.trim().is_empty()
        {
            return Err(UiError::bad_request(
                "repo, channel, and target are required",
            ));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/releases/ref",
            encode_segment(&cache)
        );
        let res: ActionResult = transport.put_json(&url, &req).await?;
        self.load_cache_releases(transport, cache).await;
        Ok(res)
    }

    pub async fn load_cache_lfs<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
    ) {
        if !validate_cache_name(&cache) {
            self.cache_lfs = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.cache_lfs = LoadState::Loading;
        let url = format!("/bff/v1/bank/caches/{}/lfs", encode_segment(&cache));
        match transport.get_json(&url).await {
            Ok(data) => self.cache_lfs = LoadState::Ready(data),
            Err(err) => self.cache_lfs = LoadState::Error(err),
        }
    }

    pub async fn load_tokens<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.tokens.is_ready() {
            self.tokens = LoadState::Loading;
        }
        match transport.get_json("/bff/v1/bank/tokens").await {
            Ok(list) => self.tokens = LoadState::Ready(list),
            Err(err) => {
                if !self.tokens.is_ready() {
                    self.tokens = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn create_token<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: CreateBankTokenReq,
    ) -> Result<CreatedBankToken, UiError> {
        if (req.cache != "*" && !validate_cache_name(&req.cache)) || !validate_slug(&req.sub) {
            return Err(UiError::bad_request("invalid cache or subject"));
        }
        if !validate_validity(&req.validity) {
            return Err(UiError::bad_request("invalid validity (e.g. 12h, 30d, 1y)"));
        }
        let created: CreatedBankToken = transport.post_json("/bff/v1/bank/tokens", &req).await?;
        self.last_created_token = Some(created.clone());
        self.load_tokens(transport).await;
        Ok(created)
    }

    pub async fn revoke_token<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        id: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/bank/tokens/{}", encode_segment(&id));
        let res: ActionResult = transport.delete_json(&path).await?;
        self.load_tokens(transport).await;
        Ok(res)
    }

    pub async fn revoke_external_jti<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: RevokeJtiReq,
    ) -> Result<ActionResult, UiError> {
        if req.jti.trim().is_empty() {
            return Err(UiError::bad_request("JTI is required"));
        }
        let res: ActionResult = transport
            .post_json("/bff/v1/bank/tokens/revoke-jti", &req)
            .await?;
        self.load_tokens(transport).await;
        Ok(res)
    }

    pub async fn load_pin_token<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.pin_token.is_ready() {
            self.pin_token = LoadState::Loading;
        }
        match transport.get_json("/bff/v1/bank/pin-token").await {
            Ok(status) => self.pin_token = LoadState::Ready(status),
            Err(err) => {
                if !self.pin_token.is_ready() {
                    self.pin_token = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn reveal_pin_token<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
    ) -> Result<PinTokenStatus, UiError> {
        let status: PinTokenStatus = transport
            .post_empty("/bff/v1/bank/pin-token/reveal")
            .await?;
        self.pin_token = LoadState::Ready(status.clone());
        Ok(status)
    }

    pub async fn preview_prune<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: Option<String>,
    ) -> Result<PrunePreviewResult, UiError> {
        self.prune_preview = LoadState::Loading;
        let path = match cache.as_deref().filter(|c| !c.is_empty()) {
            Some(c) => {
                if !validate_cache_name(c) {
                    let err = UiError::bad_request("invalid cache name");
                    self.prune_preview = LoadState::Error(err.clone());
                    return Err(err);
                }
                format!("/bff/v1/bank/clean/preview?cache={}", encode_segment(c))
            }
            None => "/bff/v1/bank/clean/preview".to_owned(),
        };
        match transport.post_empty::<PrunePreviewResult>(&path).await {
            Ok(res) => {
                self.prune_preview = LoadState::Ready(res.clone());
                Ok(res)
            }
            Err(err) => {
                self.prune_preview = LoadState::Error(err.clone());
                Err(err)
            }
        }
    }

    pub async fn prune_unpinned<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: Option<String>,
    ) -> Result<ActionResult, UiError> {
        let path = match cache.as_deref().filter(|c| !c.is_empty()) {
            Some(c) => {
                if !validate_cache_name(c) {
                    return Err(UiError::bad_request("invalid cache name"));
                }
                format!("/bff/v1/bank/clean?cache={}", encode_segment(c))
            }
            None => "/bff/v1/bank/clean".to_owned(),
        };
        let res: ActionResult = transport.post_empty(&path).await?;
        self.prune_preview = LoadState::Idle;
        self.load_overview(transport).await;
        if let Some(active) = self.active_cache.clone()
            && self.paths.is_ready()
        {
            let page = self.path_page.max(1);
            self.load_paths(transport, active, page).await;
        }
        Ok(res)
    }

    pub async fn trigger_gc<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = transport.post_empty("/bff/v1/bank/gc").await?;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn trigger_gc_all<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = transport.post_empty("/bff/v1/bank/gc-all").await?;
        self.prune_preview = LoadState::Idle;
        self.load_overview(transport).await;
        if let Some(active) = self.active_cache.clone()
            && self.paths.is_ready()
        {
            let page = self.path_page.max(1);
            self.load_paths(transport, active, page).await;
        }
        Ok(res)
    }

    pub async fn load_ssh_keys<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.ssh_keys.is_ready() {
            self.ssh_keys = LoadState::Loading;
        }
        match transport.get_json("/bff/v1/bank/ssh-keys").await {
            Ok(list) => self.ssh_keys = LoadState::Ready(list),
            Err(err) => {
                if !self.ssh_keys.is_ready() {
                    self.ssh_keys = LoadState::Error(err);
                }
            }
        }
    }

    pub async fn add_ssh_key<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: CreateBankSshKeyReq,
    ) -> Result<BankSshKeyItem, UiError> {
        if req.name.trim().is_empty() || req.public_key.trim().is_empty() {
            return Err(UiError::bad_request("name and public key are required"));
        }
        let item: BankSshKeyItem = transport.post_json("/bff/v1/bank/ssh-keys", &req).await?;
        self.load_ssh_keys(transport).await;
        Ok(item)
    }

    pub async fn delete_ssh_key<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        id: String,
    ) -> Result<ActionResult, UiError> {
        let path = format!("/bff/v1/bank/ssh-keys/{}", encode_segment(&id));
        let res: ActionResult = transport.delete_json(&path).await?;
        self.load_ssh_keys(transport).await;
        Ok(res)
    }

    pub async fn load_deleted_caches<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        self.deleted_caches = LoadState::Loading;
        match transport
            .get_json::<Vec<CacheSummary>>("/bff/v1/bank/caches?include_deleted=true")
            .await
        {
            Ok(list) => {
                let deleted: Vec<CacheSummary> = list
                    .into_iter()
                    .filter(|c| c.deleted_at.is_some())
                    .collect();
                self.deleted_caches = LoadState::Ready(deleted);
            }
            Err(err) => self.deleted_caches = LoadState::Error(err),
        }
    }

    pub async fn restore_cache<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let url = format!("/bff/v1/bank/caches/{}/restore", encode_segment(&cache));
        let res: ActionResult = transport.post_empty(&url).await?;
        self.load_overview(transport).await;
        self.load_deleted_caches(transport).await;
        Ok(res)
    }

    pub async fn load_nar_ls<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        hash: String,
    ) {
        if !validate_cache_name(&cache) || hash.trim().is_empty() {
            self.nar_ls = LoadState::Error(UiError::bad_request("invalid cache or hash"));
            return;
        }
        self.nar_ls = LoadState::Loading;
        let url = format!(
            "/bff/v1/bank/caches/{}/nar-ls/{}",
            encode_segment(&cache),
            encode_segment(hash.trim())
        );
        match transport.get_json(&url).await {
            Ok(doc) => self.nar_ls = LoadState::Ready(doc),
            Err(err) => self.nar_ls = LoadState::Error(err),
        }
    }

    pub async fn patch_artifact<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        req: PatchArtifactReq,
    ) -> Result<ArtifactEntry, UiError> {
        if !validate_cache_name(&cache) || req.path.trim().is_empty() {
            return Err(UiError::bad_request("invalid cache or artifact path"));
        }
        let url = format!("/bff/v1/bank/caches/{}/artifacts", encode_segment(&cache));
        let updated: ArtifactEntry = transport.patch_json(&url, &req).await?;
        self.load_cache_artifacts(transport, cache, None, None, None)
            .await;
        Ok(updated)
    }

    pub async fn delete_release_ref<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        repo: String,
        channel: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) || repo.trim().is_empty() || channel.trim().is_empty() {
            return Err(UiError::bad_request("invalid cache, repo, or channel"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/releases/ref?repo={}&channel={}",
            encode_segment(&cache),
            encode_segment(repo.trim()),
            encode_segment(channel.trim())
        );
        let res: ActionResult = transport.delete_json(&url).await?;
        self.load_cache_releases(transport, cache).await;
        Ok(res)
    }

    pub async fn delete_lfs_object<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        repo: String,
        oid: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) || repo.trim().is_empty() || oid.trim().is_empty() {
            return Err(UiError::bad_request("invalid cache, repo, or oid"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/lfs/object?repo={}&oid={}",
            encode_segment(&cache),
            encode_segment(repo.trim()),
            encode_segment(oid.trim())
        );
        let res: ActionResult = transport.delete_json(&url).await?;
        self.load_cache_lfs(transport, cache).await;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn load_upstreams<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
    ) {
        if !validate_cache_name(&cache) {
            self.upstreams = LoadState::Error(UiError::bad_request("invalid cache name"));
            return;
        }
        self.upstreams = LoadState::Loading;
        let url = format!("/bff/v1/bank/caches/{}/upstreams", encode_segment(&cache));
        match transport.get_json(&url).await {
            Ok(list) => self.upstreams = LoadState::Ready(list),
            Err(err) => self.upstreams = LoadState::Error(err),
        }
    }

    pub async fn create_upstream<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        req: CreateUpstreamReq,
    ) -> Result<CacheUpstreamItem, UiError> {
        if !validate_cache_name(&cache) || req.url.trim().is_empty() {
            return Err(UiError::bad_request("cache and upstream URL are required"));
        }
        let url = format!("/bff/v1/bank/caches/{}/upstreams", encode_segment(&cache));
        let item: CacheUpstreamItem = transport.post_json(&url, &req).await?;
        self.load_upstreams(transport, cache).await;
        Ok(item)
    }

    pub async fn update_upstream<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        id: i64,
        req: UpdateUpstreamReq,
    ) -> Result<CacheUpstreamItem, UiError> {
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/upstreams/{id}",
            encode_segment(&cache)
        );
        let item: CacheUpstreamItem = transport.patch_json(&url, &req).await?;
        self.load_upstreams(transport, cache).await;
        Ok(item)
    }

    pub async fn delete_upstream<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        id: i64,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/upstreams/{id}",
            encode_segment(&cache)
        );
        let res: ActionResult = transport.delete_json(&url).await?;
        self.load_upstreams(transport, cache).await;
        Ok(res)
    }

    pub async fn prewarm_upstream<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        id: i64,
        req: PrewarmUpstreamReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) || req.store_paths.is_empty() {
            return Err(UiError::bad_request("store paths are required"));
        }
        let url = format!(
            "/bff/v1/bank/caches/{}/upstreams/{id}/prewarm",
            encode_segment(&cache)
        );
        let res: ActionResult = transport.post_json(&url, &req).await?;
        self.load_overview(transport).await;
        self.load_upstreams(transport, cache).await;
        Ok(res)
    }

    pub async fn rotate_token<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        id: String,
        req: RotateBankTokenReq,
    ) -> Result<CreatedBankToken, UiError> {
        let url = format!("/bff/v1/bank/tokens/{}/rotate", encode_segment(&id));
        let created: CreatedBankToken = transport.post_json(&url, &req).await?;
        self.last_created_token = Some(created.clone());
        self.load_tokens(transport).await;
        Ok(created)
    }

    pub async fn preview_gc<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
    ) -> Result<GcRunEntry, UiError> {
        self.gc_preview = LoadState::Loading;
        match transport
            .post_empty::<GcRunEntry>("/bff/v1/bank/gc/preview")
            .await
        {
            Ok(res) => {
                self.gc_preview = LoadState::Ready(res.clone());
                Ok(res)
            }
            Err(err) => {
                self.gc_preview = LoadState::Error(err.clone());
                Err(err)
            }
        }
    }

    pub async fn load_gc_runs<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        if !self.gc_runs.is_ready() {
            self.gc_runs = LoadState::Loading;
        }
        match transport.get_json("/bff/v1/bank/gc/runs").await {
            Ok(list) => self.gc_runs = LoadState::Ready(list),
            Err(err) => {
                if !self.gc_runs.is_ready() {
                    self.gc_runs = LoadState::Error(err);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{CacheSummary, PathRetentionState, StorePathItem};
    use halo_core::MockHaloTransport;
    use std::collections::BTreeMap;
    use std::task::{Context, Poll, Waker};

    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(v) => return v,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[test]
    fn wildcard_token_and_path_filters_and_refresh_preserve_ready() {
        let mock = MockHaloTransport::new();
        let ov = BankOverview {
            caches: vec![CacheSummary {
                name: "bresilla".to_owned(),
                is_public: true,
                pruned: true,
                ..CacheSummary::default()
            }],
            ..BankOverview::default()
        };
        mock.push_json("GET", "/bff/v1/bank/overview", &ov);
        mock.push_json(
            "POST",
            "/bff/v1/bank/tokens",
            &CreatedBankToken {
                id: "jti-1".to_owned(),
                token: "jwt-secret".to_owned(),
                sub: "ci".to_owned(),
                cache: "*".to_owned(),
                access: "pull and push".to_owned(),
            },
        );
        mock.push_json("GET", "/bff/v1/bank/tokens", &Vec::<IssuedToken>::new());
        mock.push_json(
            "GET",
            "/bff/v1/bank/caches/bresilla/paths?page=1&state=unpinned&system=x86_64-linux&q=eva",
            &PathListResult {
                items: vec![StorePathItem {
                    store_path: "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-eva-1.0".to_owned(),
                    hash: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                    name: "eva-1.0".to_owned(),
                    nar_size_bytes: 1234,
                    created_at: "2026-01-01T00:00:00Z".to_owned(),
                    state: Some(PathRetentionState::Unpinned),
                    held_by_pins: Vec::new(),
                    system: "x86_64-linux".to_owned(),
                    download_count: 0,
                }],
                total: 1,
                page: 1,
                total_pages: 1,
                counts: BTreeMap::new(),
                systems: vec!["x86_64-linux".to_owned()],
            },
        );
        mock.push_err(
            "GET",
            "/bff/v1/bank/overview",
            UiError::upstream("transient"),
        );

        let mut store = BankStore::default();
        block_on(store.load_overview(&mock));
        assert!(store.overview.is_ready());

        let created = block_on(store.create_token(
            &mock,
            CreateBankTokenReq {
                cache: "*".to_owned(),
                sub: "ci".to_owned(),
                access: "push".to_owned(),
                validity: "1y".to_owned(),
                alg: None,
            },
        ))
        .unwrap();
        assert_eq!(created.cache, "*");

        store.path_state_filter = Some("unpinned".to_owned());
        store.path_system_filter = Some("x86_64-linux".to_owned());
        store.path_query = "eva".to_owned();
        block_on(store.load_paths(&mock, "bresilla".to_owned(), 1));
        assert_eq!(store.paths.data().unwrap().total, 1);

        block_on(store.load_overview(&mock));
        assert!(store.overview.is_ready());
    }

    #[test]
    fn custom_validity_and_prune_preview_work() {
        assert!(validate_validity("12h"));
        assert!(validate_validity("90d"));
        assert!(validate_validity("1y"));
        assert!(!validate_validity(""));
        assert!(!validate_validity("30"));
        assert!(!validate_validity("days"));

        let mock = MockHaloTransport::new();
        mock.push_json(
            "POST",
            "/bff/v1/bank/clean/preview?cache=bresilla",
            &PrunePreviewResult {
                cache: Some("bresilla".to_owned()),
                count: 3,
                reclaimable_bytes: 123456,
                sample_paths: Vec::new(),
            },
        );
        let mut store = BankStore::default();
        let prev = block_on(store.preview_prune(&mock, Some("bresilla".to_owned()))).unwrap();
        assert_eq!(prev.count, 3);
        assert_eq!(prev.reclaimable_bytes, 123456);
    }
}

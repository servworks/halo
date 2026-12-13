//! Renderer-agnostic state store for the `bank` binary cache, pins, tokens, and artifacts app.

use crate::protocol::{
    BankOverview, CreateBankTokenReq, CreateCacheReq, CreatedBankToken, IssuedToken,
    PathListResult, PutPinReq,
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
}

#[derive(Debug, Clone, Default)]
pub struct BankStore {
    pub overview: LoadState<BankOverview>,
    pub active_cache: Option<String>,
    pub path_state_filter: Option<String>,
    pub path_query: String,
    pub path_page: usize,
    pub paths: LoadState<PathListResult>,
    pub tokens: LoadState<Vec<IssuedToken>>,
    pub last_created_token: Option<CreatedBankToken>,
}

impl BankStore {
    pub async fn load_overview<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        self.overview = LoadState::Loading;
        match transport.get_json("/bff/v1/bank/overview").await {
            Ok(ov) => self.overview = LoadState::Ready(ov),
            Err(err) => self.overview = LoadState::Error(err),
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
        self.active_cache = Some(cache.clone());
        self.path_page = page.max(1);
        self.paths = LoadState::Loading;

        let mut path = format!(
            "/bff/v1/bank/caches/{}/paths?page={}",
            encode_segment(&cache),
            self.path_page
        );
        if let Some(ref st) = self.path_state_filter {
            path.push_str("&state=");
            path.push_str(&encode_segment(st));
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

    pub async fn create_cache<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: CreateCacheReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&req.name) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let res: ActionResult = transport.post_json("/bff/v1/bank/caches", &req).await?;
        self.load_overview(transport).await;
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
        }
        self.load_overview(transport).await;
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
        let res: ActionResult = transport.put_json("/bff/v1/bank/pins", &req).await?;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn delete_pin<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        cache: String,
        name: String,
    ) -> Result<ActionResult, UiError> {
        if !validate_cache_name(&cache) || !validate_pin_name(&name) {
            return Err(UiError::bad_request("invalid cache or pin name"));
        }
        let path = format!(
            "/bff/v1/bank/pins/{}/{}",
            encode_segment(&cache),
            encode_segment(&name)
        );
        let res: ActionResult = transport.delete_json(&path).await?;
        self.load_overview(transport).await;
        Ok(res)
    }

    pub async fn load_tokens<T: HaloTransport + ?Sized>(&mut self, transport: &T) {
        self.tokens = LoadState::Loading;
        match transport.get_json("/bff/v1/bank/tokens").await {
            Ok(list) => self.tokens = LoadState::Ready(list),
            Err(err) => self.tokens = LoadState::Error(err),
        }
    }

    pub async fn create_token<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
        req: CreateBankTokenReq,
    ) -> Result<CreatedBankToken, UiError> {
        if !validate_cache_name(&req.cache) || !validate_slug(&req.sub) {
            return Err(UiError::bad_request("invalid cache or subject"));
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

    pub async fn trigger_gc<T: HaloTransport + ?Sized>(
        &mut self,
        transport: &T,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = transport.post_empty("/bff/v1/bank/gc").await?;
        self.load_overview(transport).await;
        Ok(res)
    }
}

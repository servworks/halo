//! Renderer-agnostic state store for the `bank` binary cache, pins, tokens, and maintenance app.

use crate::protocol::{
    BankOverview, CreateBankTokenReq, CreateCacheReq, CreatedBankToken, IssuedToken,
    PathListResult, PinTokenStatus, PutPinReq, UpdateCacheReq, VALIDITIES,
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

#[derive(Debug, Clone, Default)]
pub struct BankStore {
    pub overview: LoadState<BankOverview>,
    pub active_cache: Option<String>,
    pub path_state_filter: Option<String>,
    pub path_system_filter: Option<String>,
    pub path_query: String,
    pub path_page: usize,
    pub paths: LoadState<PathListResult>,
    pub tokens: LoadState<Vec<IssuedToken>>,
    pub last_created_token: Option<CreatedBankToken>,
    pub pin_token: LoadState<PinTokenStatus>,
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
        if !validate_cache_name(&cache) {
            return Err(UiError::bad_request("invalid cache name"));
        }
        let path = format!("/bff/v1/bank/caches/{}", encode_segment(&cache));
        let res: ActionResult = transport
            .patch_json(&path, &UpdateCacheReq { is_public })
            .await?;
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
        if !VALIDITIES.contains(&req.validity.as_str()) {
            return Err(UiError::bad_request("invalid validity"));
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
        self.load_overview(transport).await;
        if let Some(active) = self.active_cache.clone()
            && self.paths.is_ready()
        {
            let page = self.path_page.max(1);
            self.load_paths(transport, active, page).await;
        }
        Ok(res)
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
            },
        ))
        .unwrap();
        assert_eq!(created.cache, "*");

        store.path_state_filter = Some("unpinned".to_owned());
        store.path_system_filter = Some("x86_64-linux".to_owned());
        store.path_query = "eva".to_owned();
        block_on(store.load_paths(&mock, "bresilla".to_owned(), 1));
        assert_eq!(store.paths.data().unwrap().total, 1);

        // Background load_overview failure must keep existing Ready overview mounted
        block_on(store.load_overview(&mock));
        assert!(store.overview.is_ready());
    }
}

//! Pure Rust state store for the `gate` identity, PQ tokens, revocations, and policies plugin.

use crate::protocol::{
    AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreatePersonReq, CreatedGateToken,
    GateSnapshot, IdGroup, UpdatePersonReq, UpsertPolicyReq,
};
use halo_core::{HaloTransport, HaloTransportExt, format::validate_slug};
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
pub struct GateStore {
    pub snapshot: LoadState<GateSnapshot>,
    pub group_category_filter: String,
    pub search_query: String,
    pub last_created_token: Option<CreatedGateToken>,
}

impl GateStore {
    pub fn group_category(name: &str) -> &'static str {
        if name.starts_with("idm_") || name.starts_with("system_") {
            "system"
        } else if name.ends_with("_users") || name.ends_with("_admins") {
            "site"
        } else {
            "custom"
        }
    }

    pub fn filtered_groups(&self) -> Vec<&IdGroup> {
        let Some(snap) = self.snapshot.data() else {
            return Vec::new();
        };
        let cat = self.group_category_filter.trim().to_ascii_lowercase();
        let q = self.search_query.trim().to_ascii_lowercase();
        snap.groups
            .iter()
            .filter(|g| {
                (cat.is_empty() || cat == "all" || Self::group_category(&g.name) == cat)
                    && (q.is_empty() || g.name.to_ascii_lowercase().contains(&q))
            })
            .collect()
    }

    pub async fn refresh<T: HaloTransport + ?Sized>(&mut self, api: &T) {
        self.snapshot = LoadState::Loading;
        match api.get_json::<GateSnapshot>("/bff/v1/gate/snapshot").await {
            Ok(snap) => self.snapshot = LoadState::Ready(snap),
            Err(err) => self.snapshot = LoadState::Error(err),
        }
    }

    pub async fn create_person<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreatePersonReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) || req.display_name.trim().is_empty() {
            return Err(UiError::bad_request("invalid username or display name"));
        }
        let res: ActionResult = api.post_json("/bff/v1/gate/persons", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn update_person<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        name: String,
        mut req: UpdatePersonReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&name) {
            return Err(UiError::bad_request("invalid person slug"));
        }
        if req
            .legal_name
            .as_deref()
            .is_some_and(|v| v.trim().is_empty())
        {
            req.legal_name = None;
        }
        let url = format!("/bff/v1/gate/persons/{}", encode_segment(&name));
        let res: ActionResult = api.patch_json(&url, &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_group<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateGroupReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.name) {
            return Err(UiError::bad_request("invalid group name"));
        }
        let res: ActionResult = api.post_json("/bff/v1/gate/groups", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn create_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: CreateGateTokenReq,
    ) -> Result<CreatedGateToken, UiError> {
        if !validate_slug(&req.sub) {
            return Err(UiError::bad_request("invalid token subject"));
        }
        let created: CreatedGateToken = api.post_json("/bff/v1/gate/tokens", &req).await?;
        self.last_created_token = Some(created.clone());
        self.refresh(api).await;
        Ok(created)
    }

    pub async fn revoke_token<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        jti: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/gate/tokens/{}", encode_segment(jti));
        let res: ActionResult = api.delete_json(&url).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn revoke_all_my_tokens<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
    ) -> Result<ActionResult, UiError> {
        let res: ActionResult = api.post_empty("/bff/v1/gate/tokens/revoke-all").await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn upsert_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        req: UpsertPolicyReq,
    ) -> Result<ActionResult, UiError> {
        if !validate_slug(&req.group) {
            return Err(UiError::bad_request("invalid group name"));
        }
        let res: ActionResult = api.put_json("/bff/v1/gate/policies", &req).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn delete_policy<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        group: &str,
    ) -> Result<ActionResult, UiError> {
        let url = format!("/bff/v1/gate/policies/{}", encode_segment(group));
        let res: ActionResult = api.delete_json(&url).await?;
        self.refresh(api).await;
        Ok(res)
    }

    pub async fn add_redirect_url<T: HaloTransport + ?Sized>(
        &mut self,
        api: &T,
        client: String,
        req: AddRedirectUrlReq,
    ) -> Result<ActionResult, UiError> {
        if !req.url.starts_with("https://") && !req.url.starts_with("http://127.0.0.1") {
            return Err(UiError::bad_request(
                "redirect URL must use https:// or loopback http",
            ));
        }
        let url = format!("/bff/v1/gate/oauth2/{}/redirects", encode_segment(&client));
        let res: ActionResult = api.post_json(&url, &req).await?;
        self.refresh(api).await;
        Ok(res)
    }
}

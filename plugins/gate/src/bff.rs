//! Gate BFF plugin: direct Gate + Kanidm HTTP client, PQ JWS tokens, revocations, policies, and JWKS.

use crate::protocol::{
    AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreateOAuth2Req, CreatePersonReq,
    CreateSaReq, CreateSaTokenReq, CreatedGateToken, CreatedSecretResp, DomainDisplayNameReq,
    GateGroupPolicy, GateJwksKey, GateRevocationEntry, GateSnapshot, GateTokenEntry,
    GroupMemberReq, IdDomainInfo, IdGroup, IdPerson, IdServiceAccount, OAuth2Client, PersonSession,
    RecycledObject, ReviveReq, ServiceAccountToken, ToggleFlagReq, UpdateGroupReq, UpdatePersonReq,
    UpsertPolicyReq,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::HeaderMap,
    routing::{delete, get, patch, post, put},
};
use halo_core::format::validate_slug;
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    check_readyz, env_cred_or_path, env_str, fetch_readyz, proxy_add_ssh_key, proxy_delete_ssh_key,
    proxy_list_ssh_keys, send_json_with_token, send_text_with_token,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem, routes::encode_segment,
};
use reqwest::Method;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct GatePluginConfig {
    pub gate_url: String,
    pub gate_token_file: Option<PathBuf>,
    pub kanidm_url: String,
    pub kanidm_token_file: Option<PathBuf>,
    pub kanidm_insecure_tls: bool,
    pub public_origin: String,
    pub cache_ttl_secs: u64,
}

impl Default for GatePluginConfig {
    fn default() -> Self {
        Self {
            gate_url: "http://127.0.0.1:8443".to_owned(),
            gate_token_file: None,
            kanidm_url: "https://127.0.0.1:18443".to_owned(),
            kanidm_token_file: None,
            kanidm_insecure_tls: false,
            public_origin: "https://gate.bresilla.com".to_owned(),
            cache_ttl_secs: 3,
        }
    }
}

impl GatePluginConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = env_str("GATE_URL") {
            cfg.gate_url = v;
        }
        cfg.gate_token_file = env_cred_or_path("GATE_TOKEN_FILE", "gate-token");
        if let Some(v) = env_str("KANIDM_URL") {
            cfg.kanidm_url = v;
        }
        cfg.kanidm_token_file = env_cred_or_path("KANIDM_TOKEN_FILE", "kanidm-token");
        cfg.kanidm_insecure_tls = env_str("KANIDM_INSECURE_TLS")
            .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"));
        if let Some(v) = env_str("HALO_PUBLIC_ORIGIN") {
            cfg.public_origin = v.trim_end_matches('/').to_owned();
        }
        if let Some(v) = env_str("HALO_CACHE_TTL_SECS")
            && let Ok(secs) = v.parse::<u64>()
        {
            cfg.cache_ttl_secs = secs;
        }
        cfg
    }
}

pub struct GatePlugin {
    backend: Arc<GateBackend>,
}

impl GatePlugin {
    pub fn new(cfg: GatePluginConfig) -> Self {
        let gate_http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let kanidm_http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .danger_accept_invalid_certs(cfg.kanidm_insecure_tls)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let cache = BffCache::new(Duration::from_secs(cfg.cache_ttl_secs.max(1)), 512);
        let backend = GateBackend::new(
            gate_http,
            kanidm_http,
            cfg.gate_url,
            cfg.kanidm_url,
            TokenFileLoader::new(cfg.gate_token_file),
            TokenFileLoader::new(cfg.kanidm_token_file),
            cfg.public_origin,
            cache,
        );
        Self {
            backend: Arc::new(backend),
        }
    }

    pub fn from_env() -> Self {
        Self::new(GatePluginConfig::from_env())
    }

    pub fn backend(&self) -> &GateBackend {
        &self.backend
    }
}

struct GateRouteState {
    host: Arc<BffHost>,
    backend: Arc<GateBackend>,
}

impl HaloBffPlugin for GatePlugin {
    fn id(&self) -> &'static str {
        "gate"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn router(&self, host: Arc<BffHost>) -> anyhow::Result<Router> {
        let state = Arc::new(GateRouteState {
            host,
            backend: Arc::clone(&self.backend),
        });
        Ok(Router::new()
            .route("/bff/v1/gate/snapshot", get(gate_snapshot))
            .route("/bff/v1/gate/persons", post(gate_create_person))
            .route(
                "/bff/v1/gate/persons/{name}",
                patch(gate_update_person).delete(gate_delete_person),
            )
            .route(
                "/bff/v1/gate/persons/{name}/reset-token",
                post(gate_create_reset_token),
            )
            .route("/bff/v1/gate/persons/{name}/lock", post(gate_lock_person))
            .route(
                "/bff/v1/gate/persons/{name}/unlock",
                post(gate_unlock_person),
            )
            .route("/bff/v1/gate/groups", post(gate_create_group))
            .route(
                "/bff/v1/gate/groups/{name}",
                patch(gate_update_group).delete(gate_delete_group),
            )
            .route(
                "/bff/v1/gate/groups/{name}/members",
                post(gate_add_group_member),
            )
            .route(
                "/bff/v1/gate/groups/{name}/members/{member}",
                delete(gate_remove_group_member),
            )
            .route("/bff/v1/gate/oauth2", post(gate_create_oauth2))
            .route("/bff/v1/gate/oauth2/{client}", delete(gate_delete_oauth2))
            .route(
                "/bff/v1/gate/oauth2/{client}/redirects",
                post(gate_add_redirect_url),
            )
            .route(
                "/bff/v1/gate/oauth2/{client}/reset-secret",
                post(gate_reset_oauth2_secret),
            )
            .route(
                "/bff/v1/gate/oauth2/{client}/{flag}",
                post(gate_toggle_oauth2_flag),
            )
            .route("/bff/v1/gate/service-accounts", post(gate_create_sa))
            .route(
                "/bff/v1/gate/service-accounts/{name}",
                delete(gate_delete_sa),
            )
            .route(
                "/bff/v1/gate/service-accounts/{name}/tokens",
                post(gate_create_sa_token),
            )
            .route(
                "/bff/v1/gate/service-accounts/{name}/tokens/{id}",
                delete(gate_revoke_sa_token),
            )
            .route(
                "/bff/v1/gate/system/domain/displayname",
                post(gate_update_domain_displayname),
            )
            .route(
                "/bff/v1/gate/system/recycle-bin/revive",
                post(gate_revive_object),
            )
            .route("/bff/v1/gate/tokens", post(gate_create_token))
            .route(
                "/bff/v1/gate/tokens/revoke-all",
                post(gate_revoke_all_my_tokens),
            )
            .route("/bff/v1/gate/tokens/{jti}", delete(gate_revoke_token))
            .route("/bff/v1/gate/policies", put(gate_upsert_policy))
            .route("/bff/v1/gate/policies/{group}", delete(gate_delete_policy))
            .with_state(state))
    }

    fn readiness(&self) -> BoxFuture<'_, (String, String)> {
        Box::pin(async move {
            let url = format!("{}/readyz", self.backend.gate_url);
            let status = check_readyz(&self.backend.gate_http, &url).await;
            ("gate".to_owned(), status)
        })
    }

    fn list_ssh_keys(&self, _id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(async move { self.backend.list_ssh_keys().await }))
    }

    fn add_ssh_key(
        &self,
        _id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            if !halo_core::format::validate_ssh_pubkey(&req.public_key) {
                return Err(BffError::bad_request("invalid OpenSSH public key"));
            }
            self.backend.add_ssh_key(&req).await
        }))
    }

    fn delete_ssh_key(
        &self,
        _id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        Some(Box::pin(async move {
            self.backend.delete_ssh_key(&key_id).await?;
            Ok(ActionResult {
                ok: true,
                message: "SSH key removed".to_owned(),
                redirect: None,
            })
        }))
    }
}

async fn gate_snapshot(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<GateSnapshot>> {
    let id = state.host.require_signed_in(&headers)?;
    let full = state.backend.snapshot().await?;
    if id.is_admin_for("gate") {
        return Ok(Json(full));
    }
    let uname = id.user.as_deref().unwrap_or("");
    let me = full
        .persons
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(uname) || p.spn.starts_with(&format!("{uname}@")));
    let my_groups: Vec<String> = me.as_ref().map(|p| p.groups.clone()).unwrap_or_default();
    let visible_apps: Vec<OAuth2Client> = full
        .oauth2_clients
        .into_iter()
        .filter(|cl| {
            cl.scope_maps
                .keys()
                .any(|g| my_groups.iter().any(|mg| mg.eq_ignore_ascii_case(g)))
                || my_groups.iter().any(|mg| {
                    let low = mg.to_ascii_lowercase();
                    let cname = cl.name.to_ascii_lowercase();
                    low == format!("{cname}_users")
                        || low == format!("{cname}_admins")
                        || low == format!("{cname}_admin")
                })
        })
        .collect();
    Ok(Json(GateSnapshot {
        domain: full.domain,
        readyz: full.readyz,
        jwks_keys: Vec::new(),
        persons: me.into_iter().collect(),
        groups: Vec::new(),
        oauth2_clients: visible_apps,
        service_accounts: Vec::new(),
        tokens: Vec::new(),
        revocations: Vec::new(),
        policies: Vec::new(),
        recycle_bin: Vec::new(),
    }))
}

async fn gate_delete_person(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.delete_person(&name).await?))
}

async fn gate_create_reset_token(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<CreatedSecretResp>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.create_reset_token(&name).await?))
}

async fn gate_lock_person(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.set_person_lock(&name, true).await?))
}

async fn gate_unlock_person(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.set_person_lock(&name, false).await?))
}

async fn gate_update_group(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<UpdateGroupReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.update_group(&name, &req).await?))
}

async fn gate_delete_group(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.delete_group(&name).await?))
}

async fn gate_add_group_member(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<GroupMemberReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state.backend.add_group_member(&name, &req.member).await?,
    ))
}

async fn gate_remove_group_member(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((name, member)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state.backend.remove_group_member(&name, &member).await?,
    ))
}

async fn gate_create_oauth2(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateOAuth2Req>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.create_oauth2(&req).await?))
}

async fn gate_delete_oauth2(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(client): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.delete_oauth2(&client).await?))
}

async fn gate_reset_oauth2_secret(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(client): Path<String>,
) -> BffResult<Json<CreatedSecretResp>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.reset_oauth2_secret(&client).await?))
}

async fn gate_toggle_oauth2_flag(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((client, flag)): Path<(String, String)>,
    Json(req): Json<ToggleFlagReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state
            .backend
            .toggle_oauth2_flag(&client, &flag, req.enabled)
            .await?,
    ))
}

async fn gate_create_sa(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateSaReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.create_service_account(&req).await?))
}

async fn gate_delete_sa(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.delete_service_account(&name).await?))
}

async fn gate_create_sa_token(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<CreateSaTokenReq>,
) -> BffResult<Json<CreatedSecretResp>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.create_sa_token(&name, &req).await?))
}

async fn gate_revoke_sa_token(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.revoke_sa_token(&name, &id).await?))
}

async fn gate_update_domain_displayname(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<DomainDisplayNameReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state
            .backend
            .update_domain_display_name(&req.display_name)
            .await?,
    ))
}

async fn gate_revive_object(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<ReviveReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.revive_object(&req.name).await?))
}

async fn gate_create_person(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreatePersonReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.create_person(&req).await?))
}

async fn gate_update_person(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<UpdatePersonReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.update_person(&name, &req).await?))
}

async fn gate_create_group(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateGroupReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.create_group(&req).await?))
}

async fn gate_create_token(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<CreateGateTokenReq>,
) -> BffResult<Json<CreatedGateToken>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.create_token(&req).await?))
}

async fn gate_revoke_token(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(jti): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.revoke_token(&jti).await?))
}

async fn gate_revoke_all_my_tokens(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.revoke_all_my_tokens().await?))
}

async fn gate_upsert_policy(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<UpsertPolicyReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.upsert_policy(&req).await?))
}

async fn gate_delete_policy(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(group): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.delete_policy(&group).await?))
}

async fn gate_add_redirect_url(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(client): Path<String>,
    Json(req): Json<AddRedirectUrlReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.add_redirect_url(&client, &req).await?))
}

pub struct GateBackend {
    gate_http: reqwest::Client,
    kanidm_http: reqwest::Client,
    gate_url: String,
    kanidm_url: String,
    gate_token: TokenFileLoader,
    kanidm_token: TokenFileLoader,
    public_origin: String,
    cache: BffCache,
}

impl GateBackend {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gate_http: reqwest::Client,
        kanidm_http: reqwest::Client,
        gate_url: String,
        kanidm_url: String,
        gate_token: TokenFileLoader,
        kanidm_token: TokenFileLoader,
        public_origin: String,
        cache: BffCache,
    ) -> Self {
        Self {
            gate_http,
            kanidm_http,
            gate_url: gate_url.trim_end_matches('/').to_owned(),
            kanidm_url: kanidm_url.trim_end_matches('/').to_owned(),
            gate_token,
            kanidm_token,
            public_origin,
            cache,
        }
    }

    pub async fn snapshot(&self) -> BffResult<GateSnapshot> {
        const KEY: &str = "gate:snapshot";
        if let Some(cached) = self.cache.get_json::<GateSnapshot>(KEY).await {
            return Ok(cached);
        }

        let jwks_url = format!("{}/.well-known/servworks-pq-jwks.json", self.gate_url);
        let tokens_url = format!("{}/api/v1/tokens", self.gate_url);
        let rev_url = format!("{}/api/v1/revocations", self.gate_url);
        let pol_url = format!("{}/api/v1/policies", self.gate_url);
        let person_url = format!("{}/v1/person", self.kanidm_url);
        let group_url = format!("{}/v1/group", self.kanidm_url);
        let oauth_url = format!("{}/v1/oauth2", self.kanidm_url);
        let sa_url = format!("{}/v1/service_account", self.kanidm_url);
        let recycle_url = format!("{}/v1/recycle_bin", self.kanidm_url);

        let (
            readyz,
            jwks_val,
            tokens_val,
            rev_val,
            pol_val,
            persons_val,
            groups_val,
            oauth_val,
            sa_val,
            recycle_val,
        ) = tokio::join!(
            fetch_readyz(&self.gate_http, &self.gate_url, "gate"),
            send_json_with_token::<serde_json::Value>(
                &self.gate_http,
                &self.gate_token,
                Method::GET,
                &jwks_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.gate_http,
                &self.gate_token,
                Method::GET,
                &tokens_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.gate_http,
                &self.gate_token,
                Method::GET,
                &rev_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.gate_http,
                &self.gate_token,
                Method::GET,
                &pol_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::GET,
                &person_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::GET,
                &group_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::GET,
                &oauth_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::GET,
                &sa_url,
                None,
                &[]
            ),
            send_json_with_token::<serde_json::Value>(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::GET,
                &recycle_url,
                None,
                &[]
            ),
        );

        let jwks_keys = jwks_val
            .ok()
            .and_then(|v| v.get("keys").and_then(|a| a.as_array()).cloned())
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(idx, k)| GateJwksKey {
                kid: k
                    .get("kid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                alg: k
                    .get("alg")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ML-DSA-65")
                    .to_owned(),
                kty: k
                    .get("kty")
                    .and_then(|v| v.as_str())
                    .unwrap_or("AKP")
                    .to_owned(),
                active: idx == 0,
            })
            .collect();

        let tokens = tokens_val
            .ok()
            .and_then(|v| v.get("tokens").and_then(|a| a.as_array()).cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|t| GateTokenEntry {
                jti: t
                    .get("jti")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                sub: t
                    .get("sub")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                name: t.get("name").and_then(|v| v.as_str()).map(str::to_owned),
                alg: t
                    .get("alg")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ML-DSA-65")
                    .to_owned(),
                audiences: str_array(t.get("audiences")),
                admin: t.get("admin").and_then(|v| v.as_bool()).unwrap_or(false),
                created_at: t.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0),
                expires_at: t.get("expires_at").and_then(|v| v.as_i64()).unwrap_or(0),
                revoked_at: t.get("revoked_at").and_then(|v| v.as_i64()),
            })
            .collect();

        let revocations = rev_val
            .ok()
            .and_then(|v| v.get("revocations").and_then(|a| a.as_array()).cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|r| GateRevocationEntry {
                jti: r
                    .get("jti")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                sub: r.get("sub").and_then(|v| v.as_str()).map(str::to_owned),
                revoked_at: r.get("revoked_at").and_then(|v| v.as_i64()).unwrap_or(0),
                reason: r.get("reason").and_then(|v| v.as_str()).map(str::to_owned),
                expires_at: r.get("expires_at").and_then(|v| v.as_i64()),
            })
            .collect();

        let policies = pol_val
            .ok()
            .and_then(|v| v.get("policies").and_then(|a| a.as_array()).cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|p| GateGroupPolicy {
                group: p
                    .get("group")
                    .or_else(|| p.get("group_name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                description: p
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                admin: p.get("admin").and_then(|v| v.as_bool()).unwrap_or(false),
                audiences: str_array(p.get("audiences")),
                claims: p
                    .get("claims")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({})),
                updated_at: p.get("updated_at").and_then(|v| v.as_i64()).unwrap_or(0),
            })
            .collect();

        let persons = parse_kanidm_persons(persons_val.ok());
        let groups = parse_kanidm_groups(groups_val.ok());
        let oauth2_clients = parse_kanidm_oauth2(oauth_val.ok());
        let service_accounts = parse_kanidm_service_accounts(sa_val.ok());
        let recycle_bin = parse_kanidm_recycle(recycle_val.ok());

        let domain_url = format!("{}/v1/domain", self.kanidm_url);
        let domain_val = send_json_with_token::<serde_json::Value>(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::GET,
            &domain_url,
            None,
            &[],
        )
        .await
        .ok();
        let d_attrs = domain_val
            .as_ref()
            .and_then(|v| v.get("attrs"))
            .or(domain_val.as_ref());
        let domain_name = d_attrs
            .map(|a| first_attr(a, "domain_name"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "gate.bresilla.com".to_owned());
        let domain_display = d_attrs
            .map(|a| first_attr(a, "domain_display_name"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Servworks Gate".to_owned());
        let domain_uuid = d_attrs
            .map(|a| first_attr(a, "domain_uuid"))
            .unwrap_or_default();
        let domain_level = d_attrs
            .map(|a| first_attr(a, "version"))
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(10);

        let snap = GateSnapshot {
            domain: IdDomainInfo {
                domain: domain_name,
                display_name: domain_display,
                uuid: domain_uuid,
                level: domain_level,
                kanidm_url: self.kanidm_url.clone(),
                public_origin: self.public_origin.clone(),
            },
            readyz,
            jwks_keys,
            persons,
            groups,
            oauth2_clients,
            service_accounts,
            tokens,
            revocations,
            policies,
            recycle_bin,
        };
        self.cache.put_json(KEY, &snap).await;
        Ok(snap)
    }

    pub async fn create_person(&self, req: &CreatePersonReq) -> BffResult<ActionResult> {
        if !validate_slug(&req.name) || req.display_name.trim().is_empty() {
            return Err(BffError::bad_request("invalid person name or display name"));
        }
        let mut attrs = serde_json::Map::new();
        attrs.insert("name".to_owned(), serde_json::json!([req.name]));
        attrs.insert(
            "displayname".to_owned(),
            serde_json::json!([req.display_name]),
        );
        if let Some(mail) = req.mail.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            attrs.insert("mail".to_owned(), serde_json::json!([mail]));
        }
        let body = serde_json::json!({ "attrs": attrs });
        let url = format!("{}/v1/person", self.kanidm_url);
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("person '{}' created", req.name),
            redirect: None,
        })
    }

    /// Updates a person while omitting blank `legal_name` so Kanidm never errors on empty attributes.
    pub async fn update_person(
        &self,
        name: &str,
        req: &UpdatePersonReq,
    ) -> BffResult<ActionResult> {
        if !validate_slug(name) {
            return Err(BffError::bad_request("invalid person slug"));
        }
        let mut attrs = serde_json::Map::new();
        if let Some(dn) = req
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            attrs.insert("displayname".to_owned(), serde_json::json!([dn]));
        }
        if let Some(ln) = req
            .legal_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            attrs.insert("legalname".to_owned(), serde_json::json!([ln]));
        }
        let mails: Vec<&str> = req
            .mail
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .collect();
        if !mails.is_empty() {
            attrs.insert("mail".to_owned(), serde_json::json!(mails));
        }
        if attrs.is_empty() {
            return Err(BffError::bad_request(
                "no non-empty fields provided for update",
            ));
        }
        let body = serde_json::json!({ "attrs": attrs });
        let url = format!("{}/v1/person/{}", self.kanidm_url, encode_segment(name));
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::PATCH,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("person '{name}' updated"),
            redirect: None,
        })
    }

    pub async fn create_group(&self, req: &CreateGroupReq) -> BffResult<ActionResult> {
        if !validate_slug(&req.name) {
            return Err(BffError::bad_request("invalid group name"));
        }
        let mut attrs = serde_json::Map::new();
        attrs.insert("name".to_owned(), serde_json::json!([req.name]));
        if !req.description.trim().is_empty() {
            attrs.insert(
                "description".to_owned(),
                serde_json::json!([req.description.trim()]),
            );
        }
        let body = serde_json::json!({ "attrs": attrs });
        let url = format!("{}/v1/group", self.kanidm_url);
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("group '{}' created", req.name),
            redirect: None,
        })
    }

    pub async fn create_token(&self, req: &CreateGateTokenReq) -> BffResult<CreatedGateToken> {
        let url = format!("{}/api/v1/tokens", self.gate_url);
        let body = serde_json::to_value(req).map_err(|e| BffError::internal(e.to_string()))?;
        let val: serde_json::Value = send_json_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(CreatedGateToken {
            jti: val
                .get("jti")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            token: val
                .get("token")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            sub: val
                .get("sub")
                .and_then(|v| v.as_str())
                .unwrap_or(&req.sub)
                .to_owned(),
            alg: val
                .get("alg")
                .and_then(|v| v.as_str())
                .unwrap_or("ML-DSA-65")
                .to_owned(),
            expires_at: val.get("expires_at").and_then(|v| v.as_i64()).unwrap_or(0),
        })
    }

    pub async fn revoke_token(&self, jti: &str) -> BffResult<ActionResult> {
        let url = format!("{}/api/v1/tokens/{}", self.gate_url, encode_segment(jti));
        let _ = send_text_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::DELETE,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("token {jti} revoked"),
            redirect: None,
        })
    }

    pub async fn revoke_all_my_tokens(&self) -> BffResult<ActionResult> {
        let url = format!("{}/api/v1/tokens/revoke-all", self.gate_url);
        let _ = send_text_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::POST,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: "all active tokens revoked".to_owned(),
            redirect: None,
        })
    }

    pub async fn upsert_policy(&self, req: &UpsertPolicyReq) -> BffResult<ActionResult> {
        if !validate_slug(&req.group) {
            return Err(BffError::bad_request("invalid group name"));
        }
        let url = format!(
            "{}/api/v1/policies/{}",
            self.gate_url,
            encode_segment(&req.group)
        );
        let body = serde_json::json!({
            "description": req.description,
            "admin": req.admin,
            "audiences": req.audiences,
            "claims": req.claims,
        });
        let _ = send_text_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::PUT,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("policy for '{}' saved", req.group),
            redirect: None,
        })
    }

    pub async fn delete_policy(&self, group: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/api/v1/policies/{}",
            self.gate_url,
            encode_segment(group)
        );
        let _ = send_text_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::DELETE,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("policy for '{group}' deleted"),
            redirect: None,
        })
    }

    pub async fn add_redirect_url(
        &self,
        client: &str,
        req: &AddRedirectUrlReq,
    ) -> BffResult<ActionResult> {
        if !validate_slug(client) {
            return Err(BffError::bad_request("invalid OAuth2 client name"));
        }
        let url = format!(
            "{}/v1/oauth2/{}/_attr/oauth2_rs_sup_redirect_url",
            self.kanidm_url,
            encode_segment(client)
        );
        let body = serde_json::json!([req.url]);
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("supplemental redirect URL added to {client}"),
            redirect: None,
        })
    }

    pub async fn delete_person(&self, name: &str) -> BffResult<ActionResult> {
        let url = format!("{}/v1/person/{}", self.kanidm_url, encode_segment(name));
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::DELETE,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("person {name} moved to recycle bin"),
            redirect: None,
        })
    }

    pub async fn create_reset_token(&self, name: &str) -> BffResult<CreatedSecretResp> {
        let url = format!(
            "{}/v1/person/{}/_credential/_update_intent/86400",
            self.kanidm_url,
            encode_segment(name)
        );
        let val: serde_json::Value = send_json_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::GET,
            &url,
            None,
            &[],
        )
        .await?;
        let tok = val
            .get("token")
            .and_then(|v| v.as_str())
            .or_else(|| val.as_str())
            .unwrap_or("")
            .to_owned();
        let origin = self.public_origin.trim_end_matches('/');
        let secret = if tok.starts_with("http") {
            tok
        } else {
            format!("{origin}/ui/reset?token={tok}")
        };
        Ok(CreatedSecretResp {
            label: format!("24h enrollment link for {name}"),
            secret,
        })
    }

    pub async fn set_person_lock(&self, name: &str, locked: bool) -> BffResult<ActionResult> {
        let url = format!(
            "{}/v1/person/{}/_attr/account_expire",
            self.kanidm_url,
            encode_segment(name)
        );
        if locked {
            let body = serde_json::json!(["1970-01-01T00:00:00Z"]);
            let _ = send_text_with_token(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::PUT,
                &url,
                Some(&body),
                &[],
            )
            .await?;
        } else {
            let _ = send_text_with_token(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::DELETE,
                &url,
                None,
                &[],
            )
            .await?;
        }
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!(
                "person {name} {}",
                if locked { "locked" } else { "unlocked" }
            ),
            redirect: None,
        })
    }

    pub async fn update_group(&self, name: &str, req: &UpdateGroupReq) -> BffResult<ActionResult> {
        if let Some(desc) = &req.description {
            let url = format!(
                "{}/v1/group/{}/_attr/description",
                self.kanidm_url,
                encode_segment(name)
            );
            let body = serde_json::json!([desc]);
            let _ = send_text_with_token(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::PUT,
                &url,
                Some(&body),
                &[],
            )
            .await?;
        }
        if let Some(cred) = req.credential_type_minimum.as_deref() {
            let en_url = format!(
                "{}/v1/group/{}/_account_policy/_enable",
                self.kanidm_url,
                encode_segment(name)
            );
            let _ = send_text_with_token(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::POST,
                &en_url,
                None,
                &[],
            )
            .await;
            let url = format!(
                "{}/v1/group/{}/_account_policy/_credential_type_minimum",
                self.kanidm_url,
                encode_segment(name)
            );
            let body = serde_json::json!(cred);
            let _ = send_text_with_token(
                &self.kanidm_http,
                &self.kanidm_token,
                Method::POST,
                &url,
                Some(&body),
                &[],
            )
            .await?;
        }
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("group {name} updated"),
            redirect: None,
        })
    }

    pub async fn delete_group(&self, name: &str) -> BffResult<ActionResult> {
        let url = format!("{}/v1/group/{}", self.kanidm_url, encode_segment(name));
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::DELETE,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("group {name} deleted"),
            redirect: None,
        })
    }

    pub async fn add_group_member(&self, group: &str, member: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/v1/group/{}/_attr/member",
            self.kanidm_url,
            encode_segment(group)
        );
        let body = serde_json::json!([member]);
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("added {member} to {group}"),
            redirect: None,
        })
    }

    pub async fn remove_group_member(&self, group: &str, member: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/v1/group/{}/_attr/member",
            self.kanidm_url,
            encode_segment(group)
        );
        let body = serde_json::json!([member]);
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::DELETE,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("removed {member} from {group}"),
            redirect: None,
        })
    }

    pub async fn create_oauth2(&self, req: &CreateOAuth2Req) -> BffResult<ActionResult> {
        let kind = if req.public { "_public" } else { "_basic" };
        let url = format!("{}/v1/oauth2/{kind}", self.kanidm_url);
        let body = serde_json::json!({
            "attrs": {
                "name": [req.name],
                "displayname": [req.display_name],
                "oauth2_rs_origin_landing": [req.origin_landing],
            }
        });
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("OAuth2 client {} created", req.name),
            redirect: None,
        })
    }

    pub async fn delete_oauth2(&self, client: &str) -> BffResult<ActionResult> {
        let url = format!("{}/v1/oauth2/{}", self.kanidm_url, encode_segment(client));
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::DELETE,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("OAuth2 client {client} deleted"),
            redirect: None,
        })
    }

    pub async fn reset_oauth2_secret(&self, client: &str) -> BffResult<CreatedSecretResp> {
        let url = format!(
            "{}/v1/oauth2/{}/_basic_secret",
            self.kanidm_url,
            encode_segment(client)
        );
        let secret = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::GET,
            &url,
            None,
            &[],
        )
        .await?
        .trim_matches('"')
        .to_owned();
        Ok(CreatedSecretResp {
            label: format!("OAuth2 client secret for {client}"),
            secret,
        })
    }

    pub async fn toggle_oauth2_flag(
        &self,
        client: &str,
        flag: &str,
        enabled: bool,
    ) -> BffResult<ActionResult> {
        let (path, method) = match flag {
            "pkce" => (
                format!(
                    "{}/v1/oauth2/{}/_attr/oauth2_allow_insecure_client_disable_pkce",
                    self.kanidm_url,
                    encode_segment(client)
                ),
                if enabled { Method::DELETE } else { Method::PUT },
            ),
            "short-username" => (
                format!(
                    "{}/v1/oauth2/{}/_attr/oauth2_prefer_short_username",
                    self.kanidm_url,
                    encode_segment(client)
                ),
                if enabled { Method::PUT } else { Method::DELETE },
            ),
            _ => return Err(BffError::bad_request("unknown OAuth2 flag")),
        };
        let body = if method == Method::PUT {
            Some(serde_json::json!(["true"]))
        } else {
            None
        };
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            method,
            &path,
            body.as_ref(),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("updated {flag} on {client}"),
            redirect: None,
        })
    }

    pub async fn create_service_account(&self, req: &CreateSaReq) -> BffResult<ActionResult> {
        let mut attrs = serde_json::Map::new();
        attrs.insert("name".to_owned(), serde_json::json!([req.name]));
        attrs.insert(
            "displayname".to_owned(),
            serde_json::json!([req.display_name]),
        );
        if let Some(m) = req.managed_by.as_deref().filter(|s| !s.is_empty()) {
            attrs.insert("entry_managed_by".to_owned(), serde_json::json!([m]));
        }
        let url = format!("{}/v1/service_account", self.kanidm_url);
        let body = serde_json::json!({ "attrs": attrs });
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("service account {} created", req.name),
            redirect: None,
        })
    }

    pub async fn delete_service_account(&self, name: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/v1/service_account/{}",
            self.kanidm_url,
            encode_segment(name)
        );
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::DELETE,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("service account {name} deleted"),
            redirect: None,
        })
    }

    pub async fn create_sa_token(
        &self,
        name: &str,
        req: &CreateSaTokenReq,
    ) -> BffResult<CreatedSecretResp> {
        let url = format!(
            "{}/v1/service_account/{}/_api_token",
            self.kanidm_url,
            encode_segment(name)
        );
        let body = serde_json::json!({
            "label": req.label,
            "read_write": req.read_write,
        });
        let secret = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&body),
            &[],
        )
        .await?
        .trim_matches('"')
        .to_owned();
        self.cache.invalidate("gate:snapshot").await;
        Ok(CreatedSecretResp {
            label: format!("API token {} for {name}", req.label),
            secret,
        })
    }

    pub async fn revoke_sa_token(&self, name: &str, id: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/v1/service_account/{}/_api_token/{}",
            self.kanidm_url,
            encode_segment(name),
            encode_segment(id)
        );
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::DELETE,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("API token {id} revoked"),
            redirect: None,
        })
    }

    pub async fn update_domain_display_name(&self, display_name: &str) -> BffResult<ActionResult> {
        let url = format!("{}/v1/domain/_attr/domain_display_name", self.kanidm_url);
        let body = serde_json::json!([display_name]);
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::PUT,
            &url,
            Some(&body),
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: "domain display name updated".to_owned(),
            redirect: None,
        })
    }

    pub async fn revive_object(&self, name: &str) -> BffResult<ActionResult> {
        let url = format!(
            "{}/v1/recycle_bin/{}/_revive",
            self.kanidm_url,
            encode_segment(name)
        );
        let _ = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            None,
            &[],
        )
        .await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("revived {name} from recycle bin"),
            redirect: None,
        })
    }

    pub async fn list_ssh_keys(&self) -> BffResult<Vec<SshKeyItem>> {
        proxy_list_ssh_keys(&self.gate_http, &self.gate_token, &self.gate_url, &[]).await
    }

    pub async fn add_ssh_key(&self, req: &CreateSshKeyReq) -> BffResult<SshKeyItem> {
        proxy_add_ssh_key(&self.gate_http, &self.gate_token, &self.gate_url, req, &[]).await
    }

    pub async fn delete_ssh_key(&self, id: &str) -> BffResult<()> {
        proxy_delete_ssh_key(&self.gate_http, &self.gate_token, &self.gate_url, id, &[]).await
    }
}

fn first_attr(attrs: &serde_json::Value, key: &str) -> String {
    attrs
        .get(key)
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned()
}

fn str_array(v: Option<&serde_json::Value>) -> Vec<String> {
    v.and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn strip_domain(s: &str) -> String {
    s.split('@').next().unwrap_or(s).to_owned()
}

fn parse_kanidm_persons(val: Option<serde_json::Value>) -> Vec<IdPerson> {
    val.and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let attrs = entry.get("attrs").unwrap_or(&entry);
            let name = first_attr(attrs, "name");
            let disp = first_attr(attrs, "displayname");
            let passkeys = str_array(attrs.get("passkeys"));
            let attested = str_array(attrs.get("attested_passkeys"));
            let primary_cred = first_attr(attrs, "primary_credential");
            let cred_type = if !attested.is_empty() {
                "attested_passkey"
            } else if !passkeys.is_empty() {
                "passkey"
            } else if primary_cred.to_ascii_lowercase().contains("totp")
                || primary_cred.to_ascii_lowercase().contains("mfa")
            {
                "mfa"
            } else if !primary_cred.is_empty() {
                "password"
            } else {
                "none"
            };
            let expired_at = Some(first_attr(attrs, "account_expire")).filter(|s| !s.is_empty());
            let locked = expired_at.is_some();
            let ssh_keys = str_array(attrs.get("ssh_publickey"))
                .into_iter()
                .enumerate()
                .map(|(i, raw)| {
                    let (tag, key_body) = raw
                        .split_once(':')
                        .map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned()))
                        .unwrap_or_else(|| (format!("key-{}", i + 1), raw.clone()));
                    let key_type = key_body
                        .split_whitespace()
                        .next()
                        .unwrap_or("ssh")
                        .to_owned();
                    SshKeyItem {
                        id: tag.clone(),
                        title: tag,
                        fingerprint: key_body.chars().take(36).collect(),
                        key_type,
                        public_key: Some(key_body),
                        created_at: None,
                        last_used_at: None,
                    }
                })
                .collect();
            let sessions = str_array(attrs.get("user_auth_token_session"))
                .into_iter()
                .enumerate()
                .map(|(i, s)| PersonSession {
                    id: format!("sess-{i}"),
                    label: s.chars().take(48).collect(),
                    issued_at: String::new(),
                    expiry: None,
                    scope: "readwrite".to_owned(),
                })
                .collect();
            IdPerson {
                uuid: first_attr(attrs, "uuid"),
                display_name: if disp.is_empty() { name.clone() } else { disp },
                name,
                spn: first_attr(attrs, "spn"),
                legal_name: Some(first_attr(attrs, "legalname")).filter(|s| !s.is_empty()),
                mail: str_array(attrs.get("mail")),
                groups: str_array(attrs.get("memberof"))
                    .into_iter()
                    .map(|g| strip_domain(&g))
                    .collect(),
                ssh_keys,
                credential_type: cred_type.to_owned(),
                passkey_count: (passkeys.len() + attested.len()) as u32,
                expired_at,
                locked,
                sessions,
            }
        })
        .collect()
}

fn parse_kanidm_groups(val: Option<serde_json::Value>) -> Vec<IdGroup> {
    val.and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let attrs = entry.get("attrs").unwrap_or(&entry);
            let mut members: Vec<String> = str_array(attrs.get("member"))
                .into_iter()
                .chain(str_array(attrs.get("dynmember")))
                .map(|m| strip_domain(&m))
                .collect();
            members.sort();
            members.dedup();
            let cred_min =
                Some(first_attr(attrs, "credential_type_minimum")).filter(|s| !s.is_empty());
            let has_ap_class = str_array(attrs.get("class"))
                .iter()
                .any(|c| c == "account_policy");
            IdGroup {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                spn: first_attr(attrs, "spn"),
                description: first_attr(attrs, "description"),
                members,
                account_policy_enabled: has_ap_class || cred_min.is_some(),
                credential_type_minimum: cred_min,
            }
        })
        .collect()
}

fn parse_kanidm_oauth2(val: Option<serde_json::Value>) -> Vec<OAuth2Client> {
    val.and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let attrs = entry.get("attrs").unwrap_or(&entry);
            let mut redirects = str_array(attrs.get("oauth2_rs_origin"));
            redirects.extend(str_array(attrs.get("oauth2_rs_sup_redirect_url")));
            redirects.extend(str_array(attrs.get("oauth2_rs_origin_suppl")));
            redirects.sort();
            redirects.dedup();
            let disable_pkce = first_attr(attrs, "oauth2_allow_insecure_client_disable_pkce")
                .eq_ignore_ascii_case("true");
            let legacy_crypto =
                first_attr(attrs, "oauth2_jwt_legacy_crypto_enable").eq_ignore_ascii_case("true");
            let prefer_short =
                first_attr(attrs, "oauth2_prefer_short_username").eq_ignore_ascii_case("true");
            let mut scope_maps = std::collections::BTreeMap::new();
            for raw in str_array(attrs.get("oauth2_rs_scope_map")) {
                if let Some((grp, rest)) = raw.split_once(':') {
                    let scopes: Vec<String> = rest
                        .trim()
                        .trim_matches(|c| c == '{' || c == '}' || c == '[' || c == ']')
                        .split([',', ' '])
                        .map(|s| s.trim().trim_matches('"').to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    scope_maps.insert(strip_domain(grp.trim()), scopes);
                }
            }
            OAuth2Client {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                display_name: first_attr(attrs, "displayname"),
                origin_landing: first_attr(attrs, "oauth2_rs_origin_landing"),
                origin_url: first_attr(attrs, "oauth2_rs_origin"),
                redirect_urls: redirects,
                pkce_enabled: !disable_pkce,
                legacy_crypto,
                prefer_short_username: prefer_short,
                scope_maps,
                claim_maps: Default::default(),
            }
        })
        .collect()
}

fn parse_kanidm_service_accounts(val: Option<serde_json::Value>) -> Vec<IdServiceAccount> {
    val.and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let attrs = entry.get("attrs").unwrap_or(&entry);
            let tokens = str_array(attrs.get("api_token_session"))
                .into_iter()
                .enumerate()
                .map(|(i, raw)| ServiceAccountToken {
                    id: raw
                        .split(':')
                        .next()
                        .unwrap_or(&format!("tok-{i}"))
                        .trim()
                        .to_owned(),
                    label: raw.chars().take(48).collect(),
                    read_write: raw.to_ascii_lowercase().contains("readwrite"),
                    issued_at: String::new(),
                    expiry: None,
                })
                .collect();
            IdServiceAccount {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                spn: first_attr(attrs, "spn"),
                display_name: first_attr(attrs, "displayname"),
                managed_by: strip_domain(&first_attr(attrs, "entry_managed_by")),
                groups: str_array(attrs.get("memberof"))
                    .into_iter()
                    .map(|g| strip_domain(&g))
                    .collect(),
                valid_until: Some(first_attr(attrs, "account_expire")).filter(|s| !s.is_empty()),
                tokens,
            }
        })
        .collect()
}

fn parse_kanidm_recycle(val: Option<serde_json::Value>) -> Vec<RecycledObject> {
    val.and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let attrs = entry.get("attrs").unwrap_or(&entry);
            RecycledObject {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                classes: str_array(attrs.get("class")),
            }
        })
        .collect()
}

//! Gate BFF plugin: direct Gate + Kanidm HTTP client, PQ JWS tokens, revocations, policies, and JWKS.

use crate::protocol::{
    AddGateSshKeyReq, AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreateOAuth2Req,
    CreatePersonReq, CreateSaReq, CreateSaTokenReq, CreatedGateToken, CreatedSecretResp,
    DomainDisplayNameReq, GateGroupPolicy, GateJwksDoc, GateJwksKey, GateMetrics,
    GateRevocationEntry, GateSnapshot, GateSshKeyItem, GateTokenEntry, GroupMemberReq,
    IdDomainInfo, IdGroup, IdPerson, IdServiceAccount, OAuth2ClaimMapReq, OAuth2Client,
    OAuth2ScopeMapReq, PersonSession, PersonSshKeyReq, RecycledObject, ResetTokenReq, ReviveReq,
    ServiceAccountToken, ToggleFlagReq, TokenExchangeReq, TokenExchangeResp, UpdateGroupReq,
    UpdatePersonReq, UpsertPolicyReq,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    routing::{delete, get, patch, post, put},
};
use halo_core::format::{epoch_to_iso, validate_slug, validate_ssh_pubkey};
use halo_plugin::bff::{
    BffCache, BffError, BffHost, BffResult, BoxFuture, HaloBffPlugin, TokenFileLoader,
    check_readyz, env_cred_or_path, env_str, fetch_readyz, proxy_add_ssh_key_body,
    proxy_delete_ssh_key, send_json_with_token, send_text_with_token, unix_now,
};
use halo_protocol::{
    ActionResult, CreateSshKeyReq, Identity, PluginManifest, SshKeyItem, routes::encode_segment,
};
use reqwest::Method;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const PROTECTED_SERVICE_SUBJECT: &str = "halo-ui";
const RFC8693_GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";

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
            cache_ttl_secs: 15,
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
            .route("/bff/v1/gate/revocations", get(gate_list_revocations))
            .route(
                "/bff/v1/gate/ssh-keys",
                get(gate_list_ssh_keys).post(gate_add_ssh_key),
            )
            .route("/bff/v1/gate/ssh-keys/{id}", delete(gate_delete_ssh_key))
            .route("/bff/v1/gate/token-exchange", post(gate_token_exchange))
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
            .route(
                "/bff/v1/gate/persons/{name}/ssh-keys",
                post(gate_add_person_ssh_key),
            )
            .route(
                "/bff/v1/gate/persons/{name}/ssh-keys/{tag}",
                delete(gate_delete_person_ssh_key),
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
                post(gate_add_redirect_url).delete(gate_remove_redirect_url),
            )
            .route(
                "/bff/v1/gate/oauth2/{client}/redirects/remove",
                post(gate_remove_redirect_url),
            )
            .route(
                "/bff/v1/gate/oauth2/{client}/scope-maps/{group}",
                post(gate_upsert_oauth2_scope_map).delete(gate_delete_oauth2_scope_map),
            )
            .route(
                "/bff/v1/gate/oauth2/{client}/claim-maps/{claim}/{group}",
                post(gate_upsert_oauth2_claim_map).delete(gate_delete_oauth2_claim_map),
            )
            .route(
                "/bff/v1/gate/oauth2/{client}/reset-secret",
                post(gate_reveal_oauth2_secret),
            )
            .route(
                "/bff/v1/gate/oauth2/{client}/reveal-secret",
                post(gate_reveal_oauth2_secret),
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

    fn list_ssh_keys(&self, id: Identity) -> Option<BoxFuture<'_, BffResult<Vec<SshKeyItem>>>> {
        Some(Box::pin(async move {
            let items = self.backend.list_gate_ssh_keys(&id).await?;
            Ok(items
                .into_iter()
                .map(|k| SshKeyItem {
                    id: k.id,
                    title: k.name,
                    fingerprint: k.fingerprint,
                    key_type: k.subject,
                    public_key: None,
                    created_at: k.created_at,
                    last_used_at: None,
                })
                .collect())
        }))
    }

    fn add_ssh_key(
        &self,
        _id: Identity,
        req: CreateSshKeyReq,
    ) -> Option<BoxFuture<'_, BffResult<SshKeyItem>>> {
        Some(Box::pin(async move {
            if !validate_ssh_pubkey(&req.public_key) {
                return Err(BffError::bad_request("invalid OpenSSH public key"));
            }
            self.backend
                .add_ssh_key_raw(&req.title, &req.public_key, None, None)
                .await
        }))
    }

    fn delete_ssh_key(
        &self,
        id: Identity,
        key_id: String,
    ) -> Option<BoxFuture<'_, BffResult<ActionResult>>> {
        Some(Box::pin(async move {
            self.backend.delete_ssh_key_for(&id, &key_id).await?;
            Ok(ActionResult {
                ok: true,
                message: "SSH key removed".to_owned(),
                redirect: None,
            })
        }))
    }
}

#[derive(Deserialize)]
struct RevocationsQuery {
    #[serde(default)]
    since: Option<i64>,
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
    let my_tokens: Vec<GateTokenEntry> = full
        .tokens
        .into_iter()
        .filter(|t| !uname.is_empty() && t.sub.eq_ignore_ascii_case(uname))
        .collect();
    let my_revocations: Vec<GateRevocationEntry> = full
        .revocations
        .into_iter()
        .filter(|r| {
            !uname.is_empty()
                && r.sub
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(uname))
        })
        .collect();
    Ok(Json(GateSnapshot {
        domain: full.domain,
        readyz: full.readyz,
        jwks_keys: full.jwks_keys,
        jwks: full.jwks,
        metrics: GateMetrics::default(),
        persons: me.into_iter().collect(),
        groups: Vec::new(),
        oauth2_clients: visible_apps,
        service_accounts: Vec::new(),
        tokens: my_tokens,
        revocations: my_revocations,
        policies: Vec::new(),
        recycle_bin: Vec::new(),
    }))
}

async fn gate_list_revocations(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Query(q): Query<RevocationsQuery>,
) -> BffResult<Json<Vec<GateRevocationEntry>>> {
    let id = state.host.require_signed_in(&headers)?;
    let mut rows = state.backend.list_revocations(q.since).await?;
    if !id.is_admin_for("gate") {
        let uname = id.user.as_deref().unwrap_or("");
        rows.retain(|r| {
            !uname.is_empty()
                && r.sub
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(uname))
        });
    }
    Ok(Json(rows))
}

async fn gate_list_ssh_keys(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Vec<GateSshKeyItem>>> {
    let id = state.host.require_signed_in(&headers)?;
    Ok(Json(state.backend.list_gate_ssh_keys(&id).await?))
}

async fn gate_add_ssh_key(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<AddGateSshKeyReq>,
) -> BffResult<Json<SshKeyItem>> {
    let _ = state.host.require_mutation(&headers)?;
    if req.name.trim().is_empty() {
        return Err(BffError::bad_request("SSH key name is required"));
    }
    if !validate_ssh_pubkey(&req.public_key) {
        return Err(BffError::bad_request("invalid OpenSSH public key"));
    }
    Ok(Json(
        state
            .backend
            .add_ssh_key_raw(
                req.name.trim(),
                req.public_key.trim(),
                req.audiences.as_deref(),
                req.claims.as_ref(),
            )
            .await?,
    ))
}

async fn gate_delete_ssh_key(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(id_param): Path<String>,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    state.backend.delete_ssh_key_for(&id, &id_param).await?;
    Ok(Json(ActionResult {
        ok: true,
        message: "SSH key removed".to_owned(),
        redirect: None,
    }))
}

async fn gate_token_exchange(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Json(req): Json<TokenExchangeReq>,
) -> BffResult<Json<TokenExchangeResp>> {
    let _ = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.exchange_token(&req).await?))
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
    body: Option<Json<ResetTokenReq>>,
) -> BffResult<Json<CreatedSecretResp>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    let ttl = body
        .and_then(|Json(r)| r.ttl_seconds)
        .unwrap_or(86_400)
        .clamp(300, 604_800);
    Ok(Json(state.backend.create_reset_token(&name, ttl).await?))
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

async fn gate_add_person_ssh_key(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(req): Json<PersonSshKeyReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.add_person_ssh_key(&name, &req).await?))
}

async fn gate_delete_person_ssh_key(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((name, tag)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state.backend.delete_person_ssh_key(&name, &tag).await?,
    ))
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

async fn gate_reveal_oauth2_secret(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(client): Path<String>,
) -> BffResult<Json<CreatedSecretResp>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(state.backend.reveal_oauth2_secret(&client).await?))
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

async fn gate_upsert_oauth2_scope_map(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((client, group)): Path<(String, String)>,
    Json(req): Json<OAuth2ScopeMapReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state
            .backend
            .upsert_oauth2_scope_map(&client, &group, &req.scopes)
            .await?,
    ))
}

async fn gate_delete_oauth2_scope_map(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((client, group)): Path<(String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state
            .backend
            .delete_oauth2_scope_map(&client, &group)
            .await?,
    ))
}

async fn gate_upsert_oauth2_claim_map(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((client, claim, group)): Path<(String, String, String)>,
    Json(req): Json<OAuth2ClaimMapReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state
            .backend
            .upsert_oauth2_claim_map(&client, &claim, &group, &req.values)
            .await?,
    ))
}

async fn gate_delete_oauth2_claim_map(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path((client, claim, group)): Path<(String, String, String)>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state
            .backend
            .delete_oauth2_claim_map(&client, &claim, &group)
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
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.revoke_token_for(&id, &jti).await?))
}

async fn gate_revoke_all_my_tokens(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<ActionResult>> {
    let id = state.host.require_mutation(&headers)?;
    Ok(Json(state.backend.revoke_all_my_tokens(&id).await?))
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

async fn gate_remove_redirect_url(
    State(state): State<Arc<GateRouteState>>,
    headers: HeaderMap,
    Path(client): Path<String>,
    Json(req): Json<AddRedirectUrlReq>,
) -> BffResult<Json<ActionResult>> {
    let _ = state.host.require_admin_mutation(&headers, "gate")?;
    Ok(Json(
        state.backend.remove_redirect_url(&client, &req).await?,
    ))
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
        let metrics_url = format!("{}/metrics", self.gate_url);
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
            metrics_txt,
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
            send_text_with_token(
                &self.gate_http,
                &self.gate_token,
                Method::GET,
                &metrics_url,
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

        let jwks = parse_gate_jwks(jwks_val.ok().as_ref());
        let jwks_keys = jwks.keys.clone();
        let tokens = parse_gate_tokens(tokens_val.ok().as_ref());
        let revocations = parse_gate_revocations(rev_val.ok().as_ref());
        let metrics = metrics_txt
            .ok()
            .map(|raw| parse_prometheus_metrics(&raw))
            .unwrap_or_default();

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
            jwks,
            metrics,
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

    pub async fn list_revocations(
        &self,
        since: Option<i64>,
    ) -> BffResult<Vec<GateRevocationEntry>> {
        let url = match since {
            Some(ts) if ts > 0 => format!("{}/api/v1/revocations?since={ts}", self.gate_url),
            _ => format!("{}/api/v1/revocations", self.gate_url),
        };
        let val: serde_json::Value = send_json_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::GET,
            &url,
            None,
            &[],
        )
        .await?;
        Ok(parse_gate_revocations(Some(&val)))
    }

    async fn fetch_tokens_live(&self) -> BffResult<Vec<GateTokenEntry>> {
        let url = format!("{}/api/v1/tokens", self.gate_url);
        let val: serde_json::Value = send_json_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::GET,
            &url,
            None,
            &[],
        )
        .await?;
        Ok(parse_gate_tokens(Some(&val)))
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

    pub async fn add_person_ssh_key(
        &self,
        name: &str,
        req: &PersonSshKeyReq,
    ) -> BffResult<ActionResult> {
        if !validate_slug(name) {
            return Err(BffError::bad_request("invalid person slug"));
        }
        let tag = req.tag.trim();
        let pubkey = req.pubkey.trim();
        if tag.is_empty() || !validate_slug(tag) {
            return Err(BffError::bad_request("invalid SSH key tag"));
        }
        if !validate_ssh_pubkey(pubkey) {
            return Err(BffError::bad_request("invalid OpenSSH public key"));
        }
        let url = format!(
            "{}/v1/person/{}/_ssh_pubkeys",
            self.kanidm_url,
            encode_segment(name)
        );
        let body = serde_json::json!({
            "tag": tag,
            "pubkey": pubkey,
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
            message: format!("SSH key '{tag}' added to {name}"),
            redirect: None,
        })
    }

    pub async fn delete_person_ssh_key(&self, name: &str, tag: &str) -> BffResult<ActionResult> {
        if !validate_slug(name) || tag.trim().is_empty() {
            return Err(BffError::bad_request("invalid person or SSH key tag"));
        }
        let url = format!(
            "{}/v1/person/{}/_ssh_pubkeys/{}",
            self.kanidm_url,
            encode_segment(name),
            encode_segment(tag)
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
            message: format!("SSH key '{tag}' removed from {name}"),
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
        let sub = req.sub.trim();
        if sub.is_empty() {
            return Err(BffError::bad_request("token subject is required"));
        }
        let mut claims_obj = match &req.claims {
            serde_json::Value::Object(map) => map.clone(),
            serde_json::Value::Null => serde_json::Map::new(),
            _ => return Err(BffError::bad_request("claims must be a JSON object")),
        };
        if req.admin {
            claims_obj.insert("admin".to_owned(), serde_json::Value::Bool(true));
        }

        let mut payload = serde_json::Map::new();
        payload.insert("sub".to_owned(), serde_json::json!(sub));
        if let Some(name) = req.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("name".to_owned(), serde_json::json!(name));
        }
        if let Some(ttl) = req.ttl_seconds {
            payload.insert("ttl_seconds".to_owned(), serde_json::json!(ttl));
        }
        if let Some(alg) = req.alg.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("alg".to_owned(), serde_json::json!(alg));
        }
        if !req.audiences.is_empty() {
            payload.insert("audiences".to_owned(), serde_json::json!(req.audiences));
        }
        payload.insert("claims".to_owned(), serde_json::Value::Object(claims_obj));

        let url = format!("{}/api/v1/tokens", self.gate_url);
        let body = serde_json::Value::Object(payload);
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
                .or_else(|| val.get("subject"))
                .and_then(|v| v.as_str())
                .unwrap_or(sub)
                .to_owned(),
            alg: val
                .get("alg")
                .and_then(|v| v.as_str())
                .unwrap_or("ML-DSA-65")
                .to_owned(),
            expires_at: val.get("expires_at").and_then(|v| v.as_i64()).unwrap_or(0),
        })
    }

    pub async fn exchange_token(&self, req: &TokenExchangeReq) -> BffResult<TokenExchangeResp> {
        let subject_token = req.subject_token.trim();
        let audience = req.audience.trim();
        if subject_token.is_empty() {
            return Err(BffError::bad_request("subject_token is required"));
        }
        if audience.is_empty() {
            return Err(BffError::bad_request("target audience is required"));
        }
        let mut payload = serde_json::Map::new();
        payload.insert(
            "grant_type".to_owned(),
            serde_json::json!(RFC8693_GRANT_TYPE),
        );
        payload.insert("subject_token".to_owned(), serde_json::json!(subject_token));
        payload.insert("audience".to_owned(), serde_json::json!(audience));
        if let Some(ttl) = req.ttl_seconds.filter(|&v| v > 0) {
            payload.insert("ttl_seconds".to_owned(), serde_json::json!(ttl));
        }
        if let Some(alg) = req.alg.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("alg".to_owned(), serde_json::json!(alg));
        }
        if let Some(claims) = &req.claims
            && claims.is_object()
        {
            payload.insert("claims".to_owned(), claims.clone());
        }

        let url = format!("{}/api/v1/auth/token-exchange", self.gate_url);
        let resp = self
            .gate_http
            .post(&url)
            .json(&serde_json::Value::Object(payload))
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("token exchange request failed: {e}")))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(BffError::from_upstream_response(status, &text));
        }
        let val: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| BffError::upstream(format!("invalid JSON from token-exchange: {e}")))?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(TokenExchangeResp {
            token: val
                .get("token")
                .or_else(|| val.get("access_token"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            jti: val
                .get("jti")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            sub: val
                .get("sub")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            alg: val
                .get("alg")
                .and_then(|v| v.as_str())
                .unwrap_or("ML-DSA-65")
                .to_owned(),
            audiences: str_array(val.get("audiences")),
            expires_at: val.get("expires_at").and_then(|v| v.as_i64()).unwrap_or(0),
            expires_in: val.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(0),
        })
    }

    pub async fn revoke_token_for(&self, id: &Identity, jti: &str) -> BffResult<ActionResult> {
        let jti = jti.trim();
        if jti.is_empty() {
            return Err(BffError::bad_request("token JTI is required"));
        }
        let caller = id.user.as_deref().unwrap_or("");
        let is_admin = id.is_admin_for("gate");
        let tokens = self.fetch_tokens_live().await?;
        let existing = tokens.iter().find(|t| t.jti == jti);
        if let Err(msg) = check_revoke_token_allowed(caller, is_admin, existing) {
            return Err(BffError::forbidden(msg));
        }
        self.revoke_token_raw(jti).await?;
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("token {jti} revoked"),
            redirect: None,
        })
    }

    async fn revoke_token_raw(&self, jti: &str) -> BffResult<()> {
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
        Ok(())
    }

    pub async fn revoke_all_my_tokens(&self, id: &Identity) -> BffResult<ActionResult> {
        let caller = id.user.as_deref().unwrap_or("").trim();
        let tokens = self.fetch_tokens_live().await?;
        let jtis = select_tokens_to_revoke_all(caller, &tokens).map_err(BffError::forbidden)?;
        let count = jtis.len();
        for jti in jtis {
            self.revoke_token_raw(&jti).await?;
        }
        self.cache.invalidate("gate:snapshot").await;
        Ok(ActionResult {
            ok: true,
            message: format!("revoked {count} active token(s) for {caller}"),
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

    pub async fn remove_redirect_url(
        &self,
        client: &str,
        req: &AddRedirectUrlReq,
    ) -> BffResult<ActionResult> {
        if !validate_slug(client) || req.url.trim().is_empty() {
            return Err(BffError::bad_request("invalid OAuth2 client or URL"));
        }
        let url = format!(
            "{}/v1/oauth2/{}/_attr/oauth2_rs_sup_redirect_url",
            self.kanidm_url,
            encode_segment(client)
        );
        let body = serde_json::json!([req.url.trim()]);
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
            message: format!("redirect URL removed from {client}"),
            redirect: None,
        })
    }

    pub async fn upsert_oauth2_scope_map(
        &self,
        client: &str,
        group: &str,
        scopes: &[String],
    ) -> BffResult<ActionResult> {
        if !validate_slug(client) || group.trim().is_empty() {
            return Err(BffError::bad_request("invalid OAuth2 client or group"));
        }
        let clean: Vec<&str> = scopes
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if clean.is_empty() {
            return Err(BffError::bad_request("at least one scope is required"));
        }
        let url = format!(
            "{}/v1/oauth2/{}/_scopemap/{}",
            self.kanidm_url,
            encode_segment(client),
            encode_segment(group.trim())
        );
        let body = serde_json::json!(clean);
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
            message: format!("scope map for '{group}' saved on {client}"),
            redirect: None,
        })
    }

    pub async fn delete_oauth2_scope_map(
        &self,
        client: &str,
        group: &str,
    ) -> BffResult<ActionResult> {
        if !validate_slug(client) || group.trim().is_empty() {
            return Err(BffError::bad_request("invalid OAuth2 client or group"));
        }
        let url = format!(
            "{}/v1/oauth2/{}/_scopemap/{}",
            self.kanidm_url,
            encode_segment(client),
            encode_segment(group.trim())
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
            message: format!("scope map for '{group}' removed from {client}"),
            redirect: None,
        })
    }

    pub async fn upsert_oauth2_claim_map(
        &self,
        client: &str,
        claim: &str,
        group: &str,
        values: &[String],
    ) -> BffResult<ActionResult> {
        if !validate_slug(client) || claim.trim().is_empty() || group.trim().is_empty() {
            return Err(BffError::bad_request(
                "invalid OAuth2 client, claim, or group",
            ));
        }
        let clean: Vec<&str> = values
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if clean.is_empty() {
            return Err(BffError::bad_request(
                "at least one claim value is required",
            ));
        }
        let url = format!(
            "{}/v1/oauth2/{}/_claimmap/{}/{}",
            self.kanidm_url,
            encode_segment(client),
            encode_segment(claim.trim()),
            encode_segment(group.trim())
        );
        let body = serde_json::json!(clean);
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
            message: format!("claim map '{claim}' for '{group}' saved on {client}"),
            redirect: None,
        })
    }

    pub async fn delete_oauth2_claim_map(
        &self,
        client: &str,
        claim: &str,
        group: &str,
    ) -> BffResult<ActionResult> {
        if !validate_slug(client) || claim.trim().is_empty() || group.trim().is_empty() {
            return Err(BffError::bad_request(
                "invalid OAuth2 client, claim, or group",
            ));
        }
        let url = format!(
            "{}/v1/oauth2/{}/_claimmap/{}/{}",
            self.kanidm_url,
            encode_segment(client),
            encode_segment(claim.trim()),
            encode_segment(group.trim())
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
            message: format!("claim map '{claim}' for '{group}' removed from {client}"),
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

    pub async fn create_reset_token(
        &self,
        name: &str,
        ttl_seconds: u64,
    ) -> BffResult<CreatedSecretResp> {
        let url = format!(
            "{}/v1/person/{}/_credential/_update_intent/{ttl_seconds}",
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
        let ttl_label = match ttl_seconds {
            3600 => "1h".to_owned(),
            86_400 => "24h".to_owned(),
            604_800 => "7d".to_owned(),
            other => format!("{other}s"),
        };
        Ok(CreatedSecretResp {
            label: format!("{ttl_label} enrollment link for {name}"),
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

    pub async fn reveal_oauth2_secret(&self, client: &str) -> BffResult<CreatedSecretResp> {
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
        if let Some(m) = req
            .managed_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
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
        let mut body = serde_json::Map::new();
        body.insert("label".to_owned(), serde_json::json!(req.label));
        body.insert("read_write".to_owned(), serde_json::json!(req.read_write));
        if let Some(days) = req.expiry_days.filter(|&d| d > 0) {
            let exp_ts = unix_now().saturating_add((days as i64).saturating_mul(86_400));
            body.insert("expiry".to_owned(), serde_json::json!(epoch_to_iso(exp_ts)));
        }
        let payload = serde_json::Value::Object(body);
        let secret = send_text_with_token(
            &self.kanidm_http,
            &self.kanidm_token,
            Method::POST,
            &url,
            Some(&payload),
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

    pub async fn list_gate_ssh_keys(&self, id: &Identity) -> BffResult<Vec<GateSshKeyItem>> {
        let url = format!("{}/api/v1/auth/ssh-keys", self.gate_url);
        let val: serde_json::Value = send_json_with_token(
            &self.gate_http,
            &self.gate_token,
            Method::GET,
            &url,
            None,
            &[],
        )
        .await?;
        let mut keys = parse_gate_ssh_keys(Some(&val));
        if !id.is_admin_for("gate") {
            let uname = id.user.as_deref().unwrap_or("");
            keys.retain(|k| !uname.is_empty() && k.subject.eq_ignore_ascii_case(uname));
        }
        Ok(keys)
    }

    pub async fn add_ssh_key_raw(
        &self,
        name: &str,
        public_key: &str,
        audiences: Option<&[String]>,
        claims: Option<&serde_json::Value>,
    ) -> BffResult<SshKeyItem> {
        let mut payload = serde_json::Map::new();
        payload.insert("name".to_owned(), serde_json::json!(name));
        payload.insert("public_key".to_owned(), serde_json::json!(public_key));
        if let Some(auds) = audiences.filter(|a| !a.is_empty()) {
            payload.insert("audiences".to_owned(), serde_json::json!(auds));
        }
        if let Some(c) = claims.filter(|v| v.is_object()) {
            payload.insert("claims".to_owned(), c.clone());
        }
        let body = serde_json::Value::Object(payload);
        proxy_add_ssh_key_body(
            &self.gate_http,
            &self.gate_token,
            &self.gate_url,
            name,
            public_key,
            &body,
            &[],
        )
        .await
    }

    pub async fn delete_ssh_key_for(&self, id: &Identity, key_id: &str) -> BffResult<()> {
        if !id.is_admin_for("gate") {
            let mine = self.list_gate_ssh_keys(id).await?;
            if !mine.iter().any(|k| k.id == key_id) {
                return Err(BffError::forbidden("cannot delete another user's SSH key"));
            }
        }
        proxy_delete_ssh_key(
            &self.gate_http,
            &self.gate_token,
            &self.gate_url,
            key_id,
            &[],
        )
        .await
    }
}

/// Enforces ownership and blocks revocation of the protected `halo-ui` service token.
pub fn check_revoke_token_allowed(
    caller_user: &str,
    is_admin: bool,
    existing: Option<&GateTokenEntry>,
) -> Result<(), &'static str> {
    if let Some(tok) = existing {
        if tok.sub.eq_ignore_ascii_case(PROTECTED_SERVICE_SUBJECT) {
            return Err("refusing to revoke protected halo-ui service token");
        }
        if !is_admin && !tok.sub.eq_ignore_ascii_case(caller_user) {
            return Err("insufficient permissions to revoke another user's token");
        }
        Ok(())
    } else if is_admin {
        Ok(())
    } else {
        Err("token not found or insufficient permissions")
    }
}

/// Selects only the caller's active tokens and never targets `halo-ui`.
pub fn select_tokens_to_revoke_all(
    caller_user: &str,
    tokens: &[GateTokenEntry],
) -> Result<Vec<String>, &'static str> {
    let uname = caller_user.trim();
    if uname.is_empty() {
        return Err("missing caller identity");
    }
    if uname.eq_ignore_ascii_case(PROTECTED_SERVICE_SUBJECT) {
        return Err("refusing to revoke protected halo-ui service tokens");
    }
    Ok(tokens
        .iter()
        .filter(|t| {
            t.sub.eq_ignore_ascii_case(uname)
                && !t.is_revoked()
                && !t.sub.eq_ignore_ascii_case(PROTECTED_SERVICE_SUBJECT)
        })
        .map(|t| t.jti.clone())
        .collect())
}

/// Parses Gate `/api/v1/tokens` JSON (`{"tokens": [{"subject", "revoked", ...}]}`).
pub fn parse_gate_tokens(val: Option<&serde_json::Value>) -> Vec<GateTokenEntry> {
    val.and_then(|v| v.get("tokens").and_then(|a| a.as_array()))
        .map(|arr| {
            arr.iter()
                .map(|t| {
                    let revoked_at = t.get("revoked_at").and_then(|v| v.as_i64());
                    let revoked = t
                        .get("revoked")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(revoked_at.is_some());
                    GateTokenEntry {
                        jti: t
                            .get("jti")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        sub: t
                            .get("subject")
                            .or_else(|| t.get("sub"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        name: t
                            .get("name")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                        alg: t
                            .get("alg")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ML-DSA-65")
                            .to_owned(),
                        audiences: str_array(t.get("audiences")),
                        admin: t.get("admin").and_then(|v| v.as_bool()).unwrap_or(false),
                        created_at: t.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0),
                        expires_at: t.get("expires_at").and_then(|v| v.as_i64()).unwrap_or(0),
                        revoked,
                        revoked_at,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses Gate `/api/v1/revocations` JSON (`{"revoked": [{"jti", "subject", ...}]}`).
pub fn parse_gate_revocations(val: Option<&serde_json::Value>) -> Vec<GateRevocationEntry> {
    val.and_then(|v| {
        v.get("revoked")
            .or_else(|| v.get("revocations"))
            .and_then(|a| a.as_array())
    })
    .map(|arr| {
        arr.iter()
            .map(|r| GateRevocationEntry {
                jti: r
                    .get("jti")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                sub: r
                    .get("subject")
                    .or_else(|| r.get("sub"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                revoked_at: r.get("revoked_at").and_then(|v| v.as_i64()).unwrap_or(0),
                reason: r.get("reason").and_then(|v| v.as_str()).map(str::to_owned),
                expires_at: r
                    .get("expires_at")
                    .and_then(|v| v.as_i64())
                    .filter(|&ts| ts > 0),
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Parses Gate `/.well-known/servworks-pq-jwks.json` into a full rotation-aware descriptor.
pub fn parse_gate_jwks(val: Option<&serde_json::Value>) -> GateJwksDoc {
    let Some(v) = val else {
        return GateJwksDoc::default();
    };
    let issuer = v
        .get("issuer")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let algorithms = str_array(v.get("algorithms"));
    let primary_pk = v
        .get("mldsa65_public_key")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let keys: Vec<GateJwksKey> = v
        .get("keys")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .enumerate()
                .map(|(idx, k)| {
                    let public_key = k
                        .get("public_key")
                        .or_else(|| k.get("x"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned();
                    let active = match primary_pk.as_deref() {
                        Some(pk) if !public_key.is_empty() => pk == public_key,
                        _ => idx == 0,
                    };
                    GateJwksKey {
                        kid: k
                            .get("kid")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        alg: k
                            .get("alg")
                            .and_then(|x| x.as_str())
                            .unwrap_or("ML-DSA-65")
                            .to_owned(),
                        kty: k
                            .get("kty")
                            .and_then(|x| x.as_str())
                            .unwrap_or("AKP")
                            .to_owned(),
                        active,
                        public_key,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let raw_json = serde_json::to_string_pretty(v).unwrap_or_default();
    GateJwksDoc {
        issuer,
        algorithms,
        mldsa65_public_key: primary_pk,
        keys,
        raw_json,
    }
}

/// Parses Prometheus text exposition from Gate `/metrics`.
pub fn parse_prometheus_metrics(raw: &str) -> GateMetrics {
    let mut m = GateMetrics::default();
    let mut matched = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(metric_part) = parts.next() else {
            continue;
        };
        let Some(val_str) = parts.next() else {
            continue;
        };
        let metric_name = metric_part.split('{').next().unwrap_or(metric_part);
        let Ok(val) = val_str
            .parse::<u64>()
            .or_else(|_| val_str.parse::<f64>().map(|f| f.max(0.0) as u64))
        else {
            continue;
        };
        match metric_name {
            "gate_auth_ok_total" => {
                m.auth_ok_total = val;
                matched = true;
            }
            "gate_auth_denied_total" => {
                m.auth_denied_total = val;
                matched = true;
            }
            "gate_tokens_minted_total" => {
                m.tokens_minted_total = val;
                matched = true;
            }
            "gate_tokens_revoked_total" => {
                m.tokens_revoked_total = val;
                matched = true;
            }
            "gate_forward_auth_ok_total" => {
                m.forward_auth_ok_total = val;
                matched = true;
            }
            "gate_forward_auth_denied_total" => {
                m.forward_auth_denied_total = val;
                matched = true;
            }
            "gate_kanidm_proxied_total" => {
                m.kanidm_proxied_total = val;
                matched = true;
            }
            _ => {}
        }
    }
    m.available = matched;
    m
}

pub fn parse_gate_ssh_keys(val: Option<&serde_json::Value>) -> Vec<GateSshKeyItem> {
    val.and_then(|v| {
        v.get("ssh_keys")
            .or_else(|| v.get("keys"))
            .and_then(|a| a.as_array())
            .or_else(|| v.as_array())
    })
    .map(|arr| {
        arr.iter()
            .map(|item| GateSshKeyItem {
                id: item
                    .get("id")
                    .and_then(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    })
                    .unwrap_or_default(),
                name: item
                    .get("name")
                    .or_else(|| item.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("key")
                    .to_owned(),
                fingerprint: item
                    .get("fingerprint")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                subject: item
                    .get("subject")
                    .or_else(|| item.get("sub"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                created_at: item.get("created_at").and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                }),
            })
            .collect()
    })
    .unwrap_or_default()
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
                    id: s
                        .split(':')
                        .next()
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("sess-{i}")),
                    label: s.chars().take(72).collect(),
                    issued_at: String::new(),
                    expiry: None,
                    scope: if s.to_ascii_lowercase().contains("readwrite") {
                        "readwrite".to_owned()
                    } else if s.to_ascii_lowercase().contains("privileged") {
                        "privileged".to_owned()
                    } else {
                        "readonly".to_owned()
                    },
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

fn parse_kanidm_claim_maps(
    attrs: &serde_json::Value,
) -> BTreeMap<String, BTreeMap<String, Vec<String>>> {
    let mut out: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    for raw in str_array(attrs.get("oauth2_rs_claim_map")) {
        let mut parts = raw.splitn(3, ':');
        let (Some(claim), Some(grp), Some(rest)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let claim = claim.trim();
        let group = strip_domain(grp.trim());
        if claim.is_empty() || group.is_empty() {
            continue;
        }
        let values: Vec<String> = rest
            .trim()
            .trim_matches(|c| c == '{' || c == '}' || c == '[' || c == ']')
            .split([',', ' '])
            .map(|s| s.trim().trim_matches('"').to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        out.entry(claim.to_owned())
            .or_default()
            .insert(group, values);
    }
    out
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
            let mut scope_maps = BTreeMap::new();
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
            let claim_maps = parse_kanidm_claim_maps(attrs);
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
                claim_maps,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gate_revocations_with_revoked_and_subject_fields() {
        let payload = serde_json::json!({
            "revoked": [
                {
                    "jti": "jti-abc",
                    "subject": "alice",
                    "revoked_at": 1_700_000_100,
                    "expires_at": 1_700_086_400
                },
                {
                    "jti": "jti-ext",
                    "subject": "unknown",
                    "revoked_at": 1_700_000_200,
                    "expires_at": 0
                }
            ]
        });
        let rows = parse_gate_revocations(Some(&payload));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].jti, "jti-abc");
        assert_eq!(rows[0].sub.as_deref(), Some("alice"));
        assert_eq!(rows[0].revoked_at, 1_700_000_100);
        assert_eq!(rows[0].expires_at, Some(1_700_086_400));
        assert_eq!(rows[1].jti, "jti-ext");
        assert_eq!(rows[1].expires_at, None);
    }

    #[test]
    fn parses_gate_tokens_with_subject_and_revoked_flag() {
        let payload = serde_json::json!({
            "tokens": [
                {
                    "jti": "t1",
                    "name": "cli-web",
                    "subject": "alice",
                    "alg": "ML-DSA-65",
                    "audiences": ["gate", "silo"],
                    "expires_at": 1_800_000_000,
                    "revoked": false,
                    "revoked_at": null,
                    "created_at": 1_700_000_000
                },
                {
                    "jti": "t2",
                    "name": "old",
                    "subject": "bob",
                    "alg": "HS512",
                    "audiences": ["bank"],
                    "expires_at": 1_800_000_000,
                    "revoked": true,
                    "revoked_at": 1_700_005_000,
                    "created_at": 1_700_000_000
                }
            ]
        });
        let rows = parse_gate_tokens(Some(&payload));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].sub, "alice");
        assert!(!rows[0].is_revoked());
        assert_eq!(rows[0].audiences, vec!["gate", "silo"]);
        assert_eq!(rows[1].sub, "bob");
        assert!(rows[1].revoked);
        assert!(rows[1].is_revoked());
        assert_eq!(rows[1].revoked_at, Some(1_700_005_000));
    }

    #[test]
    fn blocks_halo_ui_self_revocation_in_single_and_bulk_guards() {
        let halo_tok = GateTokenEntry {
            jti: "halo-admin-jti".to_owned(),
            sub: "halo-ui".to_owned(),
            revoked: false,
            ..Default::default()
        };
        let alice_tok = GateTokenEntry {
            jti: "alice-jti-1".to_owned(),
            sub: "alice".to_owned(),
            revoked: false,
            ..Default::default()
        };
        let alice_revoked = GateTokenEntry {
            jti: "alice-jti-2".to_owned(),
            sub: "alice".to_owned(),
            revoked: true,
            revoked_at: Some(1_700_000_000),
            ..Default::default()
        };
        let bob_tok = GateTokenEntry {
            jti: "bob-jti-1".to_owned(),
            sub: "bob".to_owned(),
            revoked: false,
            ..Default::default()
        };

        // Even an admin cannot revoke halo-ui's service token.
        assert!(check_revoke_token_allowed("alice", true, Some(&halo_tok)).is_err());
        assert!(check_revoke_token_allowed("halo-ui", true, Some(&halo_tok)).is_err());

        // Non-admin can revoke own token, cannot revoke bob's or unknown external JTI.
        assert!(check_revoke_token_allowed("alice", false, Some(&alice_tok)).is_ok());
        assert!(check_revoke_token_allowed("alice", false, Some(&bob_tok)).is_err());
        assert!(check_revoke_token_allowed("alice", false, None).is_err());

        // Admin can revoke bob's token and external JTI tombstones.
        assert!(check_revoke_token_allowed("alice", true, Some(&bob_tok)).is_ok());
        assert!(check_revoke_token_allowed("alice", true, None).is_ok());

        // Bulk revoke-all only selects caller's active tokens and refuses halo-ui.
        let all = vec![halo_tok, alice_tok, alice_revoked, bob_tok];
        assert!(select_tokens_to_revoke_all("halo-ui", &all).is_err());
        assert!(select_tokens_to_revoke_all("", &all).is_err());
        let selected = select_tokens_to_revoke_all("alice", &all).expect("select alice tokens");
        assert_eq!(selected, vec!["alice-jti-1"]);
    }

    #[test]
    fn parses_prometheus_metrics_counters() {
        let sample = "\
# TYPE gate_auth_ok_total counter
gate_auth_ok_total 421
# TYPE gate_auth_denied_total counter
gate_auth_denied_total 13
# TYPE gate_tokens_minted_total counter
gate_tokens_minted_total 58
# TYPE gate_tokens_revoked_total counter
gate_tokens_revoked_total 9
# TYPE gate_forward_auth_ok_total counter
gate_forward_auth_ok_total 9012
# TYPE gate_forward_auth_denied_total counter
gate_forward_auth_denied_total 44
# TYPE gate_kanidm_proxied_total counter
gate_kanidm_proxied_total 1280
";
        let m = parse_prometheus_metrics(sample);
        assert!(m.available);
        assert_eq!(m.auth_ok_total, 421);
        assert_eq!(m.auth_denied_total, 13);
        assert_eq!(m.tokens_minted_total, 58);
        assert_eq!(m.tokens_revoked_total, 9);
        assert_eq!(m.forward_auth_ok_total, 9012);
        assert_eq!(m.forward_auth_denied_total, 44);
        assert_eq!(m.kanidm_proxied_total, 1280);
    }

    #[test]
    fn parses_pq_jwks_and_claim_maps() {
        let jwks = serde_json::json!({
            "issuer": "https://gate.bresilla.com",
            "algorithms": ["ML-DSA-65", "HS512"],
            "mldsa65_public_key": "pk-primary",
            "keys": [
                {"kid": "k-old", "alg": "ML-DSA-65", "public_key": "pk-old"},
                {"kid": "k-cur", "alg": "ML-DSA-65", "public_key": "pk-primary"}
            ]
        });
        let doc = parse_gate_jwks(Some(&jwks));
        assert_eq!(doc.issuer.as_deref(), Some("https://gate.bresilla.com"));
        assert_eq!(doc.keys.len(), 2);
        assert!(!doc.keys[0].active);
        assert!(doc.keys[1].active);

        let attrs = serde_json::json!({
            "oauth2_rs_claim_map": [
                "roles:halo_admins@gate.bresilla.com: {admin, gate_admin}"
            ]
        });
        let cm = parse_kanidm_claim_maps(&attrs);
        assert_eq!(
            cm.get("roles").and_then(|g| g.get("halo_admins")).cloned(),
            Some(vec!["admin".to_owned(), "gate_admin".to_owned()])
        );
    }
}

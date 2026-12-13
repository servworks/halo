//! Pooled Gate + embedded Kanidm HTTP client (zero `kanidm` CLI subprocesses).

use crate::cache::{BffCache, TokenFileLoader};
use crate::clients::{
    fetch_readyz, proxy_add_ssh_key, proxy_delete_ssh_key, proxy_list_ssh_keys,
    send_json_with_token, send_text_with_token,
};
use crate::error::{BffError, BffResult};
use halo_core::format::validate_slug;
use halo_protocol::{
    ActionResult, CreateSshKeyReq, SshKeyItem,
    gate::{
        AddRedirectUrlReq, CreateGateTokenReq, CreateGroupReq, CreatePersonReq, CreatedGateToken,
        GateGroupPolicy, GateJwksKey, GateRevocationEntry, GateSnapshot, GateTokenEntry,
        IdDomainInfo, IdGroup, IdPerson, IdServiceAccount, OAuth2Client, RecycledObject,
        UpdatePersonReq, UpsertPolicyReq,
    },
    routes::encode_segment,
};
use reqwest::Method;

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

        let snap = GateSnapshot {
            domain: IdDomainInfo {
                domain: "gate.bresilla.com".to_owned(),
                display_name: "Servworks Gate".to_owned(),
                uuid: String::new(),
                level: 10,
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
            "{}/v1/oauth2/{}/_attr/oauth2_rs_origin_suppl",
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

fn parse_kanidm_persons(val: Option<serde_json::Value>) -> Vec<IdPerson> {
    val.and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let attrs = entry.get("attrs").unwrap_or(&entry);
            IdPerson {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                spn: first_attr(attrs, "spn"),
                display_name: first_attr(attrs, "displayname"),
                legal_name: Some(first_attr(attrs, "legalname")).filter(|s| !s.is_empty()),
                mail: str_array(attrs.get("mail")),
                groups: str_array(attrs.get("memberof")),
                ssh_keys: Vec::new(),
                credential_type: "passkey".to_owned(),
                passkey_count: 0,
                expired_at: None,
                locked: false,
                sessions: Vec::new(),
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
            IdGroup {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                spn: first_attr(attrs, "spn"),
                description: first_attr(attrs, "description"),
                members: str_array(attrs.get("member")),
                account_policy_enabled: !str_array(attrs.get("class"))
                    .iter()
                    .all(|c| c != "account_policy"),
                credential_type_minimum: Some(first_attr(attrs, "credential_type_minimum"))
                    .filter(|s| !s.is_empty()),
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
            redirects.extend(str_array(attrs.get("oauth2_rs_origin_suppl")));
            OAuth2Client {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                display_name: first_attr(attrs, "displayname"),
                origin_landing: first_attr(attrs, "oauth2_rs_origin_landing"),
                origin_url: first_attr(attrs, "oauth2_rs_origin"),
                redirect_urls: redirects,
                pkce_enabled: true,
                legacy_crypto: false,
                prefer_short_username: true,
                scope_maps: Default::default(),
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
            IdServiceAccount {
                uuid: first_attr(attrs, "uuid"),
                name: first_attr(attrs, "name"),
                spn: first_attr(attrs, "spn"),
                display_name: first_attr(attrs, "displayname"),
                managed_by: String::new(),
                groups: str_array(attrs.get("memberof")),
                valid_until: None,
                tokens: Vec::new(),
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

//! OIDC + PKCE + nonce authentication, global sign-out, __Host- CSRF, and alias-domain same-origin.

use crate::config::{HaloConfig, OidcConfig, RunMode};
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit},
};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD, engine::general_purpose::URL_SAFE_NO_PAD};
use halo_plugin::bff::{BffError, BffResult, HostAuth};
use halo_protocol::Identity;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::sync::RwLock;
use url::Url;
use zeroize::Zeroizing;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Deserialize)]
struct DiscoveryDoc {
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    userinfo_endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TxPayload {
    state: String,
    verifier: String,
    nonce: String,
    rd: String,
    exp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionPayload {
    user: String,
    sub: String,
    roles: Vec<String>,
    exp: i64,
}

struct CachedDiscovery {
    doc: DiscoveryDoc,
    expires_at: i64,
}

/// Manages OIDC sessions, fail-closed `id_token` + `nonce` + `userinfo.sub` validation, and sign-out.
pub struct OidcManager {
    cfg: OidcConfig,
    cipher_key: Zeroizing<[u8; 32]>,
    secure: bool,
    session_cookie: String,
    tx_cookie: String,
    http: reqwest::Client,
    discovery: RwLock<Option<CachedDiscovery>>,
}

impl OidcManager {
    pub fn new(cfg: OidcConfig, http: reqwest::Client) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(cfg.cookie_secret.as_bytes());
        let digest = hasher.finalize();
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        let secure = cfg.redirect_url.starts_with("https://");
        let session_cookie = if secure {
            format!("__Host-{}", cfg.cookie_name)
        } else {
            cfg.cookie_name.clone()
        };
        let tx_cookie = if secure {
            format!("__Host-{}_tx", cfg.cookie_name)
        } else {
            format!("{}_tx", cfg.cookie_name)
        };
        Self {
            cfg,
            cipher_key: Zeroizing::new(key),
            secure,
            session_cookie,
            tx_cookie,
            http,
            discovery: RwLock::new(None),
        }
    }

    pub fn prefix(&self) -> &str {
        &self.cfg.prefix
    }

    pub fn secure(&self) -> bool {
        self.secure
    }

    pub fn sign_out_url(&self) -> &str {
        &self.cfg.sign_out_url
    }

    fn seal<T: Serialize>(&self, payload: &T) -> anyhow::Result<String> {
        let json = serde_json::to_vec(payload)?;
        let mut iv = [0u8; 12];
        rand::fill(&mut iv);
        let cipher = Aes256Gcm::new_from_slice(self.cipher_key.as_slice())
            .map_err(|_| anyhow::anyhow!("cipher key init failed"))?;
        let ct = cipher
            .encrypt(&Nonce::from(iv), json.as_slice())
            .map_err(|_| anyhow::anyhow!("session seal failed"))?;
        let mut out = Vec::with_capacity(12 + ct.len());
        out.extend_from_slice(&iv);
        out.extend_from_slice(&ct);
        Ok(URL_SAFE_NO_PAD.encode(out))
    }

    fn unseal<T: for<'de> Deserialize<'de>>(&self, raw: &str) -> Option<T> {
        let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
        if bytes.len() < 29 {
            return None;
        }
        let (iv, ct) = bytes.split_at(12);
        let cipher = Aes256Gcm::new_from_slice(self.cipher_key.as_slice()).ok()?;
        let iv_arr: [u8; 12] = iv.try_into().ok()?;
        let plain = cipher.decrypt(&Nonce::from(iv_arr), ct).ok()?;
        serde_json::from_slice(&plain).ok()
    }

    fn cookie_header(&self, name: &str, value: &str, max_age: u64) -> String {
        format!(
            "{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{}",
            if self.secure { "; Secure" } else { "" }
        )
    }

    async fn discovery(&self) -> BffResult<DiscoveryDoc> {
        let now = unix_now();
        if let Some(cached) = self.discovery.read().await.as_ref()
            && cached.expires_at > now
        {
            return Ok(cached.doc.clone());
        }
        let url = format!("{}/.well-known/openid-configuration", self.cfg.issuer);
        let res = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("OIDC discovery failed: {e}")))?;
        if !res.status().is_success() {
            return Err(BffError::upstream(format!(
                "OIDC discovery returned HTTP {}",
                res.status()
            )));
        }
        let doc: DiscoveryDoc = res
            .json()
            .await
            .map_err(|e| BffError::upstream(format!("invalid OIDC discovery JSON: {e}")))?;
        if doc.authorization_endpoint.is_empty() || doc.token_endpoint.is_empty() {
            return Err(BffError::upstream("OIDC discovery missing endpoints"));
        }
        *self.discovery.write().await = Some(CachedDiscovery {
            doc: doc.clone(),
            expires_at: now + 3600,
        });
        Ok(doc)
    }

    /// Validates the AES-256-GCM session cookie in-process (~50us, no loopback hop).
    pub fn read_session(&self, headers: &HeaderMap) -> Option<Identity> {
        let payload = self.session_payload(headers)?;
        Some(Identity {
            user: Some(payload.user),
            roles: payload.roles.into_iter().collect(),
        })
    }

    fn session_payload(&self, headers: &HeaderMap) -> Option<SessionPayload> {
        let cookies = parse_cookies_from_headers(headers);
        let payload: SessionPayload = self.unseal(cookies.get(&self.session_cookie)?)?;
        (!payload.user.is_empty() && payload.exp > unix_now()).then_some(payload)
    }

    pub fn forward_auth_response(&self, headers: &HeaderMap) -> Response {
        let Some(identity) = self.read_session(headers) else {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::CACHE_CONTROL, "no-store")],
            )
                .into_response();
        };
        let user = identity.user.unwrap_or_default();
        let groups: String = identity.roles.into_iter().collect::<Vec<_>>().join(",");
        let mut resp_headers = HeaderMap::new();
        resp_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Ok(v) = HeaderValue::from_str(&user) {
            resp_headers.insert(HeaderName::from_static("x-auth-request-user"), v.clone());
            resp_headers.insert(
                HeaderName::from_static("x-auth-request-preferred-username"),
                v,
            );
        }
        if let Ok(v) = HeaderValue::from_str(&groups) {
            resp_headers.insert(HeaderName::from_static("x-auth-request-groups"), v);
        }
        (StatusCode::ACCEPTED, resp_headers).into_response()
    }

    pub async fn start_login(
        &self,
        headers: &HeaderMap,
        rd_param: Option<&str>,
    ) -> BffResult<Response> {
        let rd = safe_local_redirect(rd_param, "/");
        if let Some(req_host) = request_host(headers)
            && let Ok(mut cb_url) = Url::parse(&self.cfg.redirect_url)
            && let Some(cb_host) = cb_url.host_str()
        {
            let cb_authority = normalize_authority(
                &match cb_url.port() {
                    Some(p) => format!("{cb_host}:{p}"),
                    None => cb_host.to_owned(),
                },
                self.secure,
            );
            let req_norm = normalize_authority(&req_host, self.secure);
            if req_norm != cb_authority {
                cb_url.set_path(&format!("{}/start", self.cfg.prefix.trim_end_matches('/')));
                cb_url.set_query(None);
                cb_url.query_pairs_mut().append_pair("rd", &rd);
                return Ok(redirect_with_cookies(cb_url.as_str(), &[]));
            }
        }
        let doc = self.discovery().await?;
        let state = random_hex(24);
        let nonce = random_hex(24);
        let mut verifier_raw = [0u8; 32];
        rand::fill(&mut verifier_raw);
        let verifier = URL_SAFE_NO_PAD.encode(verifier_raw);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let tx = TxPayload {
            state: state.clone(),
            verifier,
            nonce: nonce.clone(),
            rd,
            exp: unix_now() + 900,
        };
        let sealed = self.seal(&tx).map_err(BffError::from)?;
        let mut auth_url = Url::parse(&doc.authorization_endpoint)
            .map_err(|e| BffError::upstream(format!("invalid authorization_endpoint: {e}")))?;
        auth_url
            .query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.cfg.client_id)
            .append_pair("redirect_uri", &self.cfg.redirect_url)
            .append_pair("scope", &self.cfg.scope)
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");

        Ok(redirect_with_cookies(
            auth_url.as_str(),
            &[self.cookie_header(&self.tx_cookie, &sealed, 900)],
        ))
    }

    pub async fn handle_callback(
        &self,
        headers: &HeaderMap,
        query: &OidcCallbackQuery,
    ) -> BffResult<Response> {
        if let Some(err) = &query.error {
            return Err(BffError::forbidden(format!("OIDC error: {err}")));
        }
        let code = query.code.as_deref().unwrap_or("");
        let state = query.state.as_deref().unwrap_or("");
        let cookies = parse_cookies_from_headers(headers);
        let tx = match cookies.get(&self.tx_cookie) {
            Some(raw) => match self.unseal::<TxPayload>(raw) {
                Some(payload) => payload,
                None => {
                    if self.read_session(headers).is_some() {
                        return Ok(redirect_with_cookies("/", &[]));
                    }
                    tracing::warn!(
                        cookie = %self.tx_cookie,
                        reason = "unseal_failed",
                        "OIDC callback rejected"
                    );
                    return Err(BffError::bad_request("invalid or expired OIDC login state"));
                }
            },
            None => {
                if self.read_session(headers).is_some() {
                    return Ok(redirect_with_cookies("/", &[]));
                }
                tracing::warn!(
                    cookie = %self.tx_cookie,
                    cookie_count = cookies.len(),
                    reason = "missing_tx_cookie",
                    "OIDC callback rejected"
                );
                return Err(BffError::bad_request("invalid or expired OIDC login state"));
            }
        };
        if code.is_empty() || state.is_empty() || tx.exp <= unix_now() {
            if self.read_session(headers).is_some() {
                return Ok(redirect_with_cookies("/", &[]));
            }
            tracing::warn!(
                cookie = %self.tx_cookie,
                expired = tx.exp <= unix_now(),
                missing_code = code.is_empty(),
                missing_state = state.is_empty(),
                "OIDC callback rejected"
            );
            return Err(BffError::bad_request("invalid or expired OIDC login state"));
        }
        if !ct_eq_str(&tx.state, state) {
            return Err(BffError::bad_request("OIDC state mismatch"));
        }

        let doc = self.discovery().await?;
        let basic = STANDARD.encode(format!("{}:{}", self.cfg.client_id, self.cfg.client_secret));
        let token_res = self
            .http
            .post(&doc.token_endpoint)
            .header(header::AUTHORIZATION, format!("Basic {basic}"))
            .header(header::ACCEPT, "application/json")
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", self.cfg.redirect_url.as_str()),
                ("code_verifier", tx.verifier.as_str()),
            ])
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("OIDC token exchange failed: {e}")))?;

        if !token_res.status().is_success() {
            let st = token_res.status();
            let text = token_res.text().await.unwrap_or_default();
            return Err(BffError::from_upstream_response(st, &text));
        }

        #[derive(Deserialize)]
        struct TokenReply {
            #[serde(default)]
            id_token: Option<String>,
            #[serde(default)]
            access_token: Option<String>,
        }
        let token_reply: TokenReply = token_res
            .json()
            .await
            .map_err(|e| BffError::upstream(format!("invalid OIDC token JSON: {e}")))?;

        // Fail closed: id_token MUST be present with matching iss, aud, exp, nonce, and sub.
        let id_token = token_reply
            .id_token
            .as_deref()
            .ok_or_else(|| BffError::forbidden("OIDC token response missing id_token"))?;
        let id_claims = decode_jwt_payload(id_token)
            .ok_or_else(|| BffError::forbidden("malformed OIDC id_token"))?;

        let now = unix_now();
        let iss = id_claims
            .get("iss")
            .and_then(|v| v.as_str())
            .map(|s| s.trim_end_matches('/'))
            .unwrap_or("");
        if iss != self.cfg.issuer {
            return Err(BffError::forbidden("OIDC issuer mismatch"));
        }
        let aud_ok = match id_claims.get("aud") {
            Some(serde_json::Value::String(s)) => s == &self.cfg.client_id,
            Some(serde_json::Value::Array(arr)) => arr
                .iter()
                .any(|v| v.as_str() == Some(self.cfg.client_id.as_str())),
            _ => false,
        };
        if !aud_ok {
            return Err(BffError::forbidden("OIDC audience mismatch"));
        }
        let exp = id_claims
            .get("exp")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| BffError::forbidden("OIDC id_token missing exp"))?;
        if exp < now - 60 {
            return Err(BffError::forbidden("OIDC id_token expired"));
        }
        let id_nonce = id_claims
            .get("nonce")
            .and_then(|v| v.as_str())
            .ok_or_else(|| BffError::forbidden("OIDC id_token missing nonce"))?;
        if !ct_eq_str(&tx.nonce, id_nonce) {
            return Err(BffError::forbidden("OIDC nonce mismatch"));
        }
        let id_sub = id_claims
            .get("sub")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| BffError::forbidden("OIDC id_token missing sub"))?
            .to_owned();

        let mut merged = id_claims;
        if let (Some(access_token), Some(userinfo_ep)) = (
            token_reply.access_token.as_deref(),
            doc.userinfo_endpoint.as_deref(),
        ) {
            let ui_res = self
                .http
                .get(userinfo_ep)
                .bearer_auth(access_token)
                .header(header::ACCEPT, "application/json")
                .send()
                .await
                .map_err(|e| BffError::upstream(format!("OIDC userinfo request failed: {e}")))?;
            if ui_res.status().is_success() {
                let ui_map: serde_json::Map<String, serde_json::Value> = ui_res
                    .json()
                    .await
                    .map_err(|e| BffError::upstream(format!("invalid userinfo JSON: {e}")))?;
                // Fail closed: userinfo.sub MUST match id_token.sub.
                let ui_sub = ui_map
                    .get("sub")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| BffError::forbidden("OIDC userinfo missing sub"))?;
                if !ct_eq_str(&id_sub, ui_sub) {
                    return Err(BffError::forbidden("OIDC userinfo sub mismatch"));
                }
                for (k, v) in ui_map {
                    merged.insert(k, v);
                }
            }
        }

        let user = extract_username(&merged)
            .ok_or_else(|| BffError::forbidden("OIDC claims missing username"))?;
        let roles = extract_roles(&merged, &self.cfg.groups_claim);
        let session = SessionPayload {
            user,
            sub: id_sub,
            roles,
            exp: now + self.cfg.session_ttl_sec as i64,
        };
        let sealed_session = self.seal(&session).map_err(BffError::from)?;

        Ok(redirect_with_cookies(
            &safe_local_redirect(Some(&tx.rd), "/"),
            &[
                self.cookie_header(
                    &self.session_cookie,
                    &sealed_session,
                    self.cfg.session_ttl_sec,
                ),
                self.cookie_header(&self.tx_cookie, "", 0),
            ],
        ))
    }

    /// Global sign-out: clears all cookies and redirects to validated logout URL or local path.
    pub fn sign_out(&self, rd_param: Option<&str>, csrf_cookie_name: &str) -> Response {
        let target = validate_logout_redirect(
            rd_param,
            &self.cfg.sign_out_url,
            &self.cfg.allowed_logout_hosts,
        );
        let csrf_clear = format!(
            "{csrf_cookie_name}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}",
            if self.secure { "; Secure" } else { "" }
        );
        redirect_with_cookies(
            &target,
            &[
                self.cookie_header(&self.session_cookie, "", 0),
                self.cookie_header(&self.tx_cookie, "", 0),
                csrf_clear,
            ],
        )
    }
}

#[test]
fn gate_link_requires_trusted_matching_subject() {
    let mut config = HaloConfig::default_for("veco", "127.0.0.1:0".parse().unwrap());
    let csrf = Arc::new(CsrfManager::new("test", None, false));
    let mut headers = HeaderMap::new();
    headers.insert("x-forwarded-preferred-username", "alice".parse().unwrap());
    config.trust_proxy_headers = false;
    let host = HaloHostAuth::new(config.clone(), None, csrf.clone());
    assert_eq!(host.verified_subject(&headers, "alice"), None);
    config.trust_proxy_headers = true;
    let host = HaloHostAuth::new(config, None, csrf);
    assert_eq!(host.verified_subject(&HeaderMap::new(), "alice"), None);
    assert_eq!(host.verified_subject(&headers, "bob"), None);
    assert_eq!(
        host.verified_subject(&headers, "alice").as_deref(),
        Some("alice")
    );
}

/// HMAC-SHA256 CSRF manager bound to `(user, __Host-cookie nonce)`.
pub struct CsrfManager {
    cookie_base: String,
    secret: Zeroizing<[u8; 32]>,
    secure: bool,
}

impl CsrfManager {
    pub fn new(cookie_base: impl Into<String>, secret_seed: Option<&str>, secure: bool) -> Self {
        let mut key = [0u8; 32];
        if let Some(seed) = secret_seed {
            let digest = Sha256::digest(format!("halo-csrf:{seed}").as_bytes());
            key.copy_from_slice(&digest);
        } else {
            rand::fill(&mut key);
        }
        Self {
            cookie_base: cookie_base.into(),
            secret: Zeroizing::new(key),
            secure,
        }
    }

    pub fn cookie_name(&self) -> String {
        if self.secure {
            format!("__Host-{}", self.cookie_base)
        } else {
            self.cookie_base.clone()
        }
    }

    fn sign(&self, user: &str, nonce: &str) -> String {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(self.secret.as_slice())
            .expect("HMAC accepts 32-byte key");
        mac.update(user.as_bytes());
        mac.update(&[0]);
        mac.update(nonce.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub fn token_and_cookie(
        &self,
        headers: &HeaderMap,
        user: Option<&str>,
    ) -> (String, Option<String>) {
        let Some(user) = user.filter(|u| !u.is_empty()) else {
            return (String::new(), None);
        };
        let name = self.cookie_name();
        let cookies = parse_cookies_from_headers(headers);
        if let Some(existing) = cookies.get(&name)
            && is_hex_64(existing)
        {
            return (self.sign(user, existing), None);
        }
        let nonce = random_hex(32);
        let set_cookie = format!(
            "{name}={nonce}; Path=/; HttpOnly; SameSite=Strict{}",
            if self.secure { "; Secure" } else { "" }
        );
        (self.sign(user, &nonce), Some(set_cookie))
    }

    pub fn verify(&self, headers: &HeaderMap, user: Option<&str>) -> bool {
        let Some(user) = user.filter(|u| !u.is_empty()) else {
            return false;
        };
        let Some(submitted) = headers
            .get("x-halo-csrf")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return false;
        };
        let cookies = parse_cookies_from_headers(headers);
        let name = self.cookie_name();
        let Some(nonce) = cookies.get(&name).filter(|n| is_hex_64(n)) else {
            return false;
        };
        let expected = self.sign(user, nonce);
        ct_eq_str(&expected, submitted)
    }
}

/// Resolves caller identity from OIDC session cookie, explicitly trusted proxy headers (OIDC-off only), or fixture mode.
pub fn resolve_identity(
    headers: &HeaderMap,
    cfg: &HaloConfig,
    oidc: Option<&OidcManager>,
) -> Identity {
    if let Some(mgr) = oidc {
        return mgr.read_session(headers).unwrap_or_default();
    }

    if cfg.trust_proxy_headers
        && let Some(user) = headers
            .get("x-forwarded-preferred-username")
            .or_else(|| headers.get("x-auth-request-user"))
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let roles: BTreeSet<String> = headers
            .get("x-forwarded-groups")
            .or_else(|| headers.get("x-auth-request-groups"))
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        return Identity {
            user: Some(user.to_owned()),
            roles,
        };
    }

    if cfg.mode == RunMode::Fixture
        && let Some(dev_user) = &cfg.dev_user
    {
        return Identity {
            user: Some(dev_user.clone()),
            roles: cfg.dev_roles.iter().cloned().collect(),
        };
    }

    Identity::default()
}

/// Checks same-origin against `public_origin`, configured `alias_origins`, and request `Host`.
pub fn check_same_origin(headers: &HeaderMap, cfg: &HaloConfig) -> bool {
    let mut allowed: Vec<String> = Vec::with_capacity(2 + cfg.alias_origins.len());
    allowed.push(cfg.public_origin.trim_end_matches('/').to_ascii_lowercase());
    for alias in &cfg.alias_origins {
        allowed.push(alias.trim_end_matches('/').to_ascii_lowercase());
    }
    let host_header = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|h| h.trim().to_ascii_lowercase());

    let matches_origin = |raw: &str| -> bool {
        let Ok(parsed) = Url::parse(raw) else {
            return false;
        };
        let origin = parsed.origin().ascii_serialization().to_ascii_lowercase();
        if allowed.iter().any(|a| a == &origin) {
            return true;
        }
        if let Some(ref host) = host_header {
            let parsed_host = match parsed.port() {
                Some(p) => format!("{}:{p}", parsed.host_str().unwrap_or("")),
                None => parsed.host_str().unwrap_or("").to_owned(),
            };
            if parsed_host.to_ascii_lowercase() == *host {
                return true;
            }
        }
        false
    };

    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        return matches_origin(origin);
    }
    if let Some(referer) = headers.get(header::REFERER).and_then(|v| v.to_str().ok()) {
        return matches_origin(referer);
    }
    headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("same-origin"))
}

pub fn parse_cookies_from_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for val in headers.get_all(header::COOKIE) {
        if let Ok(raw) = val.to_str() {
            for part in raw.split(';') {
                if let Some((k, v)) = part.split_once('=') {
                    let key = k.trim();
                    if !key.is_empty() && !out.contains_key(key) {
                        out.insert(key.to_owned(), v.trim().to_owned());
                    }
                }
            }
        }
    }
    out
}

fn normalize_authority(raw: &str, secure: bool) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if secure {
        lower.strip_suffix(":443").unwrap_or(&lower).to_owned()
    } else {
        lower.strip_suffix(":80").unwrap_or(&lower).to_owned()
    }
}

fn request_host(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

pub fn parse_cookies(header: Option<&str>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(raw) = header else {
        return out;
    };
    for part in raw.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            let key = k.trim();
            if !key.is_empty() && !out.contains_key(key) {
                out.insert(key.to_owned(), v.trim().to_owned());
            }
        }
    }
    out
}

pub fn safe_local_redirect(raw: Option<&str>, fallback: &str) -> String {
    let Some(v) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback.to_owned();
    };
    if v.starts_with('/')
        && !v.starts_with("//")
        && !v.contains('\\')
        && !v.contains('\r')
        && !v.contains('\n')
    {
        v.to_owned()
    } else {
        fallback.to_owned()
    }
}

pub fn validate_logout_redirect(
    rd_param: Option<&str>,
    default_sign_out: &str,
    allowed_hosts: &[String],
) -> String {
    if let Some(raw) = rd_param
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\r') && !s.contains('\n'))
    {
        if raw.starts_with('/') && !raw.starts_with("//") && !raw.contains('\\') {
            return raw.to_owned();
        }
        if let Ok(parsed) = Url::parse(raw)
            && parsed.scheme() == "https"
            && let Some(host) = parsed.host_str()
            && allowed_hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
        {
            return parsed.to_string();
        }
    }
    if let Ok(parsed) = Url::parse(default_sign_out)
        && parsed.scheme() == "https"
        && let Some(host) = parsed.host_str()
        && allowed_hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
    {
        return parsed.to_string();
    }
    "/".to_owned()
}

fn decode_jwt_payload(jwt: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    let mut parts = jwt.split('.');
    let _header = parts.next()?;
    let payload_b64 = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn extract_username(claims: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    for key in ["preferred_username", "name", "sub"] {
        if let Some(raw) = claims.get(key).and_then(|v| v.as_str()).map(str::trim)
            && !raw.is_empty()
        {
            return Some(
                raw.split_once('@')
                    .map(|(u, _)| u)
                    .unwrap_or(raw)
                    .to_owned(),
            );
        }
    }
    None
}

fn extract_roles(
    claims: &serde_json::Map<String, serde_json::Value>,
    groups_claim: &str,
) -> Vec<String> {
    let mut set = BTreeSet::new();
    match claims.get(groups_claim) {
        Some(serde_json::Value::String(s)) => {
            for part in s.split(',') {
                let clean = part.trim();
                if !clean.is_empty() {
                    set.insert(clean.to_owned());
                }
            }
        }
        Some(serde_json::Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    set.insert(s.to_owned());
                }
            }
        }
        _ => {}
    }
    set.into_iter().collect()
}

fn redirect_with_cookies(location: &str, cookies: &[String]) -> Response {
    let mut headers = HeaderMap::new();
    if let Ok(v) = HeaderValue::from_str(location) {
        headers.insert(header::LOCATION, v);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    for c in cookies {
        if let Ok(v) = HeaderValue::from_str(c) {
            headers.append(header::SET_COOKIE, v);
        }
    }
    (StatusCode::FOUND, headers).into_response()
}

fn ct_eq_str(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.as_bytes().ct_eq(b.as_bytes()).unwrap_u8() == 1
}

fn is_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn random_hex(n_bytes: usize) -> String {
    let mut buf = vec![0u8; n_bytes];
    rand::fill(buf.as_mut_slice());
    hex::encode(buf)
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Deserialize)]
pub struct OidcStartQuery {
    #[serde(default)]
    pub rd: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OidcCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

pub async fn oidc_auth_handler(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
) -> Response {
    match &state.oidc {
        Some(mgr) => mgr.forward_auth_response(&headers),
        None => {
            let id = resolve_identity(&headers, &state.config, None);
            if let Some(user) = id.user {
                let mut h = HeaderMap::new();
                h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                if let Ok(v) = HeaderValue::from_str(&user) {
                    h.insert(HeaderName::from_static("x-auth-request-user"), v.clone());
                    h.insert(
                        HeaderName::from_static("x-auth-request-preferred-username"),
                        v,
                    );
                }
                (StatusCode::ACCEPTED, h).into_response()
            } else {
                StatusCode::UNAUTHORIZED.into_response()
            }
        }
    }
}

pub async fn oidc_start_handler(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    Query(q): Query<OidcStartQuery>,
) -> BffResult<Response> {
    let mgr = state
        .oidc
        .as_ref()
        .ok_or_else(|| BffError::bad_request("OIDC is not configured"))?;
    mgr.start_login(&headers, q.rd.as_deref()).await
}

pub async fn oidc_callback_handler(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    Query(q): Query<OidcCallbackQuery>,
) -> BffResult<Response> {
    let mgr = state
        .oidc
        .as_ref()
        .ok_or_else(|| BffError::bad_request("OIDC is not configured"))?;
    #[cfg(feature = "plugin-gate")]
    if state.config.app == "gate" && q.error.as_deref() == Some("access_denied") {
        let mut response = crate::static_assets::gate_identity(State(state)).await;
        *response.status_mut() = StatusCode::FORBIDDEN;
        return Ok(response);
    }
    mgr.handle_callback(&headers, &q).await
}

/// Bridges `halo-bff` OIDC/CSRF/same-origin enforcement into `halo_plugin::bff::BffHost`.
pub struct HaloHostAuth {
    config: HaloConfig,
    oidc: Option<Arc<OidcManager>>,
    csrf: Arc<CsrfManager>,
}

impl HaloHostAuth {
    pub fn new(config: HaloConfig, oidc: Option<Arc<OidcManager>>, csrf: Arc<CsrfManager>) -> Self {
        Self { config, oidc, csrf }
    }
}

impl HostAuth for HaloHostAuth {
    fn resolve_identity(&self, headers: &HeaderMap) -> Identity {
        resolve_identity(headers, &self.config, self.oidc.as_deref())
    }

    fn verified_subject(&self, headers: &HeaderMap, user: &str) -> Option<String> {
        if let Some(manager) = &self.oidc {
            let session = manager.session_payload(headers)?;
            return (session.user == user && !session.sub.trim().is_empty()).then_some(session.sub);
        }
        if !self.config.trust_proxy_headers {
            return None;
        }
        let sub = headers
            .get("x-forwarded-preferred-username")?
            .to_str()
            .ok()?
            .trim();
        (!sub.is_empty() && sub == user).then(|| sub.to_owned())
    }

    fn check_same_origin(&self, headers: &HeaderMap) -> BffResult<()> {
        if check_same_origin(headers, &self.config) {
            Ok(())
        } else {
            Err(BffError::forbidden("cross-origin request rejected"))
        }
    }

    fn verify_csrf(&self, headers: &HeaderMap) -> bool {
        let id = self.resolve_identity(headers);
        self.csrf.verify(headers, id.user.as_deref())
    }
}

pub async fn oidc_sign_out_handler(
    State(state): State<Arc<crate::AppState>>,
    Query(q): Query<OidcStartQuery>,
) -> Response {
    let csrf_name = state.csrf.cookie_name();
    match &state.oidc {
        Some(mgr) => mgr.sign_out(q.rd.as_deref(), &csrf_name),
        None => redirect_with_cookies(
            &safe_local_redirect(q.rd.as_deref(), "/"),
            &[format!(
                "{csrf_name}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
            )],
        ),
    }
}

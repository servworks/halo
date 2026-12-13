//! Backend clients for all 7 Servworks applications.

pub mod bank;
pub mod cast;
pub mod gate;
pub mod info;
pub mod silo;
pub mod veco;
pub mod warp;

use crate::cache::TokenFileLoader;
use crate::error::{BffError, BffResult};
use axum::http::StatusCode;
use halo_protocol::{CreateSshKeyReq, ReadyzInfo, SshKeyItem};
use reqwest::Method;
use serde::de::DeserializeOwned;

/// Performs an authenticated JSON request with automatic bearer token reload on 401.
pub async fn send_json_with_token<T: DeserializeOwned>(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    method: Method,
    url: &str,
    body: Option<&serde_json::Value>,
    extra_headers: &[(&str, &str)],
) -> BffResult<T> {
    let text = send_text_with_token(http, token, method, url, body, extra_headers).await?;
    serde_json::from_str(&text)
        .map_err(|e| BffError::upstream(format!("failed to decode JSON from {url}: {e}")))
}

pub async fn send_text_with_token(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    method: Method,
    url: &str,
    body: Option<&serde_json::Value>,
    extra_headers: &[(&str, &str)],
) -> BffResult<String> {
    for attempt in 0..2 {
        let mut req = http.request(method.clone(), url);
        let tok = if attempt == 0 {
            token.get()
        } else {
            token.reload()
        };
        if let Some(bearer) = tok {
            req = req.bearer_auth(bearer);
        }
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }
        if let Some(json_body) = body {
            req = req.json(json_body);
        }
        let res = req
            .send()
            .await
            .map_err(|e| BffError::upstream(format!("request to {url} failed: {e}")))?;
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if status == StatusCode::UNAUTHORIZED && attempt == 0 && token.path().is_some() {
            continue;
        }
        if !status.is_success() {
            return Err(BffError::from_upstream_response(status, &text));
        }
        return Ok(text);
    }
    Err(BffError::unauthorized("upstream rejected credentials"))
}

pub async fn fetch_readyz(http: &reqwest::Client, base_url: &str, service: &str) -> ReadyzInfo {
    let url = format!("{}/readyz", base_url.trim_end_matches('/'));
    match http.get(&url).send().await {
        Ok(res) if res.status().is_success() => {
            if let Ok(val) = res.json::<serde_json::Value>().await {
                return ReadyzInfo {
                    status: val
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("ready")
                        .to_owned(),
                    service: val
                        .get("service")
                        .and_then(|v| v.as_str())
                        .unwrap_or(service)
                        .to_owned(),
                    version: val
                        .get("version")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    checks: val
                        .get("checks")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({})),
                };
            }
            ReadyzInfo {
                status: "ready".to_owned(),
                service: service.to_owned(),
                version: String::new(),
                checks: serde_json::json!({}),
            }
        }
        Ok(res) => ReadyzInfo {
            status: format!("http_{}", res.status().as_u16()),
            service: service.to_owned(),
            version: String::new(),
            checks: serde_json::json!({}),
        },
        Err(e) => ReadyzInfo {
            status: "unreachable".to_owned(),
            service: service.to_owned(),
            version: String::new(),
            checks: serde_json::json!({ "error": e.to_string() }),
        },
    }
}

pub async fn proxy_list_ssh_keys(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    extra_headers: &[(&str, &str)],
) -> BffResult<Vec<SshKeyItem>> {
    let url = format!("{}/api/v1/auth/ssh-keys", base_url.trim_end_matches('/'));
    let val: serde_json::Value =
        send_json_with_token(http, token, Method::GET, &url, None, extra_headers).await?;
    let arr = val
        .get("keys")
        .or_else(|| val.get("ssh_keys"))
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(SshKeyItem {
            id: item
                .get("id")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_default(),
            title: item
                .get("title")
                .or_else(|| item.get("name"))
                .or_else(|| item.get("comment"))
                .and_then(|v| v.as_str())
                .unwrap_or("key")
                .to_owned(),
            fingerprint: item
                .get("fingerprint")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            key_type: item
                .get("key_type")
                .or_else(|| item.get("algorithm"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned(),
            public_key: item
                .get("public_key")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            created_at: item.get("created_at").and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            }),
            last_used_at: item.get("last_used_at").and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            }),
        });
    }
    Ok(out)
}

pub async fn proxy_add_ssh_key(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    req: &CreateSshKeyReq,
    extra_headers: &[(&str, &str)],
) -> BffResult<SshKeyItem> {
    let url = format!("{}/api/v1/auth/ssh-keys", base_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "title": req.title,
        "name": req.title,
        "public_key": req.public_key,
    });
    let val: serde_json::Value =
        send_json_with_token(http, token, Method::POST, &url, Some(&body), extra_headers).await?;
    Ok(SshKeyItem {
        id: val
            .get("id")
            .and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            })
            .unwrap_or_else(|| "new".to_owned()),
        title: req.title.clone(),
        fingerprint: val
            .get("fingerprint")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        key_type: val
            .get("key_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        public_key: Some(req.public_key.clone()),
        created_at: val
            .get("created_at")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        last_used_at: None,
    })
}

pub async fn proxy_delete_ssh_key(
    http: &reqwest::Client,
    token: &TokenFileLoader,
    base_url: &str,
    id: &str,
    extra_headers: &[(&str, &str)],
) -> BffResult<()> {
    let url = format!(
        "{}/api/v1/auth/ssh-keys/{}",
        base_url.trim_end_matches('/'),
        halo_protocol::routes::encode_segment(id)
    );
    let _ = send_text_with_token(http, token, Method::DELETE, &url, None, extra_headers).await?;
    Ok(())
}

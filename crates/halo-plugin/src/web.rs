//! Web plugin SDK: `BrowserTransport`, `WebHost`, and `HaloWebPlugin` trait for Dioxus WASM plugins.

use dioxus::prelude::*;
use gloo_net::http::Request;
use halo_core::{HaloFuture, HaloTransport};
use halo_protocol::{ErrorEnvelope, Flash, PluginManifest, SessionInfo, UiError};
use std::cell::RefCell;
use std::rc::Rc;

/// Browser `HaloTransport` implementation over `fetch` with automatic `X-Halo-Csrf` injection.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct BrowserTransport {
    csrf: Rc<RefCell<String>>,
}

impl BrowserTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_csrf(&self, token: String) {
        *self.csrf.borrow_mut() = token;
    }

    fn csrf_token(&self) -> String {
        self.csrf.borrow().clone()
    }

    /// Fetches binary bytes from a same-origin path with an HTTP `Range` header (CSP-safe).
    pub async fn get_bytes_range(&self, path: &str, range: &str) -> Result<Vec<u8>, UiError> {
        let resp = Request::get(path)
            .header("Range", range)
            .send()
            .await
            .map_err(|e| UiError::upstream(format!("network error: {e}")))?;
        if !resp.ok() {
            return Err(decode_error(resp).await);
        }
        resp.binary()
            .await
            .map_err(|e| UiError::upstream(format!("binary read error: {e}")))
    }
}

impl HaloTransport for BrowserTransport {
    fn request_json(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> HaloFuture<'_, serde_json::Value> {
        let method = method.to_ascii_uppercase();
        let path = path.to_owned();
        let csrf = self.csrf_token();
        Box::pin(async move {
            let mut req = match method.as_str() {
                "GET" => Request::get(&path),
                "PUT" => Request::put(&path).header("x-halo-csrf", &csrf),
                "PATCH" => Request::patch(&path).header("x-halo-csrf", &csrf),
                "DELETE" => Request::delete(&path).header("x-halo-csrf", &csrf),
                _ => Request::post(&path).header("x-halo-csrf", &csrf),
            }
            .header("accept", "application/json");

            let resp = if let Some(payload) = body {
                req = req.header("content-type", "application/json");
                req.json(&payload)
                    .map_err(|e| UiError::bad_request(format!("encode error: {e}")))?
                    .send()
                    .await
            } else {
                req.send().await
            }
            .map_err(|e| UiError::upstream(format!("network error: {e}")))?;

            if !resp.ok() {
                return Err(decode_error(resp).await);
            }
            let text = resp
                .text()
                .await
                .map_err(|e| UiError::upstream(format!("read error: {e}")))?;
            if text.trim().is_empty() {
                return Ok(serde_json::Value::Null);
            }
            serde_json::from_str(&text)
                .map_err(|e| UiError::upstream(format!("invalid JSON response: {e}")))
        })
    }

    fn request_text(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> HaloFuture<'_, String> {
        let method = method.to_ascii_uppercase();
        let path = path.to_owned();
        let csrf = self.csrf_token();
        Box::pin(async move {
            let mut req = match method.as_str() {
                "GET" => Request::get(&path),
                "PUT" => Request::put(&path).header("x-halo-csrf", &csrf),
                "PATCH" => Request::patch(&path).header("x-halo-csrf", &csrf),
                "DELETE" => Request::delete(&path).header("x-halo-csrf", &csrf),
                _ => Request::post(&path).header("x-halo-csrf", &csrf),
            };
            let resp = if let Some(payload) = body {
                req = req.header("content-type", "application/json");
                req.json(&payload)
                    .map_err(|e| UiError::bad_request(format!("encode error: {e}")))?
                    .send()
                    .await
            } else {
                req.send().await
            }
            .map_err(|e| UiError::upstream(format!("network error: {e}")))?;

            if !resp.ok() {
                return Err(decode_error(resp).await);
            }
            resp.text()
                .await
                .map_err(|e| UiError::upstream(format!("response read error: {e}")))
        })
    }

    fn upload_multipart(
        &self,
        path: &str,
        fields: Vec<(String, String)>,
        file_field: &str,
        filename: &str,
        bytes: Vec<u8>,
    ) -> HaloFuture<'_, serde_json::Value> {
        let path = path.to_owned();
        let file_field = file_field.to_owned();
        let filename = filename.to_owned();
        let csrf = self.csrf_token();
        Box::pin(async move {
            let form = web_sys::FormData::new()
                .map_err(|_| UiError::internal("failed to construct FormData"))?;
            for (k, v) in fields {
                let _ = form.append_with_str(&k, &v);
            }
            let arr = web_sys::js_sys::Uint8Array::from(bytes.as_slice());
            let parts = web_sys::js_sys::Array::new();
            parts.push(&arr.buffer());
            let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)
                .map_err(|_| UiError::internal("failed to construct Blob"))?;
            let _ = form.append_with_blob_and_filename(&file_field, &blob, &filename);

            let resp = Request::post(&path)
                .header("accept", "application/json")
                .header("x-halo-csrf", &csrf)
                .body(form)
                .map_err(|e| UiError::bad_request(format!("multipart error: {e}")))?
                .send()
                .await
                .map_err(|e| UiError::upstream(format!("upload failed: {e}")))?;
            if !resp.ok() {
                return Err(decode_error(resp).await);
            }
            let text = resp
                .text()
                .await
                .map_err(|e| UiError::upstream(format!("read error: {e}")))?;
            serde_json::from_str(&text)
                .map_err(|e| UiError::upstream(format!("invalid JSON response: {e}")))
        })
    }
}

async fn decode_error(resp: gloo_net::http::Response) -> UiError {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if let Ok(env) = serde_json::from_str::<ErrorEnvelope>(&text) {
        return env.error;
    }
    UiError::new(
        status,
        "http_error",
        if text.trim().is_empty() {
            format!("HTTP {status}")
        } else {
            text.chars().take(240).collect()
        },
    )
}

/// Host context passed to every `HaloWebPlugin::render` invocation.
#[derive(Clone, PartialEq)]
pub struct WebHost {
    pub transport: BrowserTransport,
    pub session: Option<SessionInfo>,
    pub active_tab: String,
    pub on_section: EventHandler<String>,
    pub on_sync_section: EventHandler<String>,
    pub nav_seq: u64,
    pub manifest: PluginManifest,
}

/// Trait implemented by every compiled Dioxus web UI plugin inside `plugins/<name>/`.
pub trait HaloWebPlugin: 'static {
    fn id(&self) -> &'static str;
    fn manifest(&self) -> PluginManifest;
    fn nav_tabs(&self) -> Vec<(String, String)>;
    fn nav_section<'a>(&self, tab: &'a str) -> &'a str {
        tab.split(':').next().unwrap_or(tab)
    }
    fn nav_tabs_for_session(&self, _session: Option<&SessionInfo>) -> Vec<(String, String)> {
        self.nav_tabs()
    }
    fn create_tabs(&self, _is_admin: bool) -> Vec<(String, String, String)> {
        Vec::new()
    }
    fn account_tabs(&self, _is_admin: bool) -> Vec<(String, String)> {
        Vec::new()
    }
    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element;
}

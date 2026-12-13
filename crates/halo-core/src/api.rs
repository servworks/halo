//! Renderer-agnostic async transport trait (`HaloTransport`) and deterministic mock for testing.

use halo_protocol::{
    ActionResult, CreateSshKeyReq, PluginsListResponse, SessionInfo, SshKeyItem, UiError,
    routes::encode_segment,
};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

pub type HaloFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, UiError>> + 'a>>;

/// Generic renderer-agnostic HTTP/BFF transport implemented by `BrowserTransport` (WASM),
/// future `halo-morf`, or `MockHaloTransport` (unit tests).
pub trait HaloTransport {
    fn request_json(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> HaloFuture<'_, serde_json::Value>;

    fn request_text(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> HaloFuture<'_, String>;

    fn upload_multipart(
        &self,
        path: &str,
        fields: Vec<(String, String)>,
        file_field: &str,
        filename: &str,
        bytes: Vec<u8>,
    ) -> HaloFuture<'_, serde_json::Value>;
}

/// Typed convenience helpers available on every `HaloTransport`.
pub trait HaloTransportExt: HaloTransport {
    fn get_json<R: DeserializeOwned + 'static>(&self, path: &str) -> HaloFuture<'_, R> {
        let fut = self.request_json("GET", path, None);
        Box::pin(async move {
            let val = fut.await?;
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))
        })
    }

    fn post_json<B: Serialize, R: DeserializeOwned + 'static>(
        &self,
        path: &str,
        body: &B,
    ) -> HaloFuture<'_, R> {
        let payload = match serde_json::to_value(body) {
            Ok(v) => v,
            Err(e) => return Box::pin(async move { Err(UiError::internal(e.to_string())) }),
        };
        let fut = self.request_json("POST", path, Some(payload));
        Box::pin(async move {
            let val = fut.await?;
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))
        })
    }

    fn post_empty<R: DeserializeOwned + 'static>(&self, path: &str) -> HaloFuture<'_, R> {
        let fut = self.request_json("POST", path, None);
        Box::pin(async move {
            let val = fut.await?;
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))
        })
    }

    fn put_json<B: Serialize, R: DeserializeOwned + 'static>(
        &self,
        path: &str,
        body: &B,
    ) -> HaloFuture<'_, R> {
        let payload = match serde_json::to_value(body) {
            Ok(v) => v,
            Err(e) => return Box::pin(async move { Err(UiError::internal(e.to_string())) }),
        };
        let fut = self.request_json("PUT", path, Some(payload));
        Box::pin(async move {
            let val = fut.await?;
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))
        })
    }

    fn patch_json<B: Serialize, R: DeserializeOwned + 'static>(
        &self,
        path: &str,
        body: &B,
    ) -> HaloFuture<'_, R> {
        let payload = match serde_json::to_value(body) {
            Ok(v) => v,
            Err(e) => return Box::pin(async move { Err(UiError::internal(e.to_string())) }),
        };
        let fut = self.request_json("PATCH", path, Some(payload));
        Box::pin(async move {
            let val = fut.await?;
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))
        })
    }

    fn delete_json<R: DeserializeOwned + 'static>(&self, path: &str) -> HaloFuture<'_, R> {
        let fut = self.request_json("DELETE", path, None);
        Box::pin(async move {
            let val = fut.await?;
            serde_json::from_value(val).map_err(|e| UiError::internal(e.to_string()))
        })
    }

    fn session(&self) -> HaloFuture<'_, SessionInfo> {
        self.get_json("/bff/v1/session")
    }

    fn list_plugins(&self) -> HaloFuture<'_, PluginsListResponse> {
        self.get_json("/bff/v1/plugins")
    }

    fn list_ssh_keys(&self) -> HaloFuture<'_, Vec<SshKeyItem>> {
        self.get_json("/bff/v1/ssh-keys")
    }

    fn add_ssh_key(&self, req: &CreateSshKeyReq) -> HaloFuture<'_, SshKeyItem> {
        self.post_json("/bff/v1/ssh-keys", req)
    }

    fn delete_ssh_key(&self, id: &str) -> HaloFuture<'_, ActionResult> {
        let path = format!("/bff/v1/ssh-keys/{}", encode_segment(id));
        self.delete_json(&path)
    }
}

impl<T: HaloTransport + ?Sized> HaloTransportExt for T {}

type MockRouteMap<T> = Arc<Mutex<BTreeMap<String, VecDeque<Result<T, UiError>>>>>;

/// Deterministic in-memory mock transport for unit-testing any plugin store.
#[derive(Clone, Default)]
pub struct MockHaloTransport {
    routes: MockRouteMap<serde_json::Value>,
    text_routes: MockRouteMap<String>,
    calls: Arc<Mutex<Vec<(String, String)>>>,
}

impl MockHaloTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_json<T: Serialize>(&self, method: &str, path: &str, value: &T) {
        let key = format!("{} {path}", method.to_ascii_uppercase());
        let val = serde_json::to_value(value).expect("serialize mock json");
        self.routes
            .lock()
            .unwrap()
            .entry(key)
            .or_default()
            .push_back(Ok(val));
    }

    pub fn push_err(&self, method: &str, path: &str, err: UiError) {
        let key = format!("{} {path}", method.to_ascii_uppercase());
        self.routes
            .lock()
            .unwrap()
            .entry(key)
            .or_default()
            .push_back(Err(err));
    }

    pub fn push_text(&self, method: &str, path: &str, text: impl Into<String>) {
        let key = format!("{} {path}", method.to_ascii_uppercase());
        self.text_routes
            .lock()
            .unwrap()
            .entry(key)
            .or_default()
            .push_back(Ok(text.into()));
    }

    pub fn recorded_calls(&self) -> Vec<(String, String)> {
        self.calls.lock().unwrap().clone()
    }
}

impl HaloTransport for MockHaloTransport {
    fn request_json(
        &self,
        method: &str,
        path: &str,
        _body: Option<serde_json::Value>,
    ) -> HaloFuture<'_, serde_json::Value> {
        let m = method.to_ascii_uppercase();
        let key = format!("{m} {path}");
        self.calls.lock().unwrap().push((m, path.to_owned()));
        let res = self
            .routes
            .lock()
            .unwrap()
            .get_mut(&key)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| Ok(serde_json::json!({ "ok": true, "message": "mock ok" })));
        Box::pin(async move { res })
    }

    fn request_text(
        &self,
        method: &str,
        path: &str,
        _body: Option<serde_json::Value>,
    ) -> HaloFuture<'_, String> {
        let m = method.to_ascii_uppercase();
        let key = format!("{m} {path}");
        self.calls.lock().unwrap().push((m, path.to_owned()));
        let res = self
            .text_routes
            .lock()
            .unwrap()
            .get_mut(&key)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| Ok(String::new()));
        Box::pin(async move { res })
    }

    fn upload_multipart(
        &self,
        path: &str,
        _fields: Vec<(String, String)>,
        _file_field: &str,
        _filename: &str,
        _bytes: Vec<u8>,
    ) -> HaloFuture<'_, serde_json::Value> {
        self.request_json("POST", path, None)
    }
}

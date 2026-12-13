//! Short-TTL `moka` cache with write-triggered invalidation and mtime-aware token file loader.

use moka::future::Cache;
use serde::{Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::{Duration, SystemTime};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct BffCache {
    inner: Cache<String, serde_json::Value>,
}

impl BffCache {
    pub fn new(ttl: Duration, max_capacity: u64) -> Self {
        let inner = Cache::builder()
            .time_to_live(ttl)
            .max_capacity(max_capacity)
            .build();
        Self { inner }
    }

    pub async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let val = self.inner.get(key).await?;
        serde_json::from_value(val).ok()
    }

    pub async fn put_json<T: Serialize>(&self, key: impl Into<String>, value: &T) {
        if let Ok(val) = serde_json::to_value(value) {
            self.inner.insert(key.into(), val).await;
        }
    }

    pub async fn invalidate(&self, key: &str) {
        self.inner.invalidate(key).await;
    }

    pub fn invalidate_all(&self) {
        self.inner.invalidate_all();
    }
}

struct CachedToken {
    mtime: Option<SystemTime>,
    value: Zeroizing<String>,
}

/// Reloads a bearer token file whenever its mtime changes or after an upstream 401.
pub struct TokenFileLoader {
    path: Option<PathBuf>,
    cached: RwLock<Option<CachedToken>>,
}

impl TokenFileLoader {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            cached: RwLock::new(None),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn get(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if let Ok(guard) = self.cached.read()
            && let Some(entry) = guard.as_ref()
            && entry.mtime == mtime
        {
            return Some(entry.value.as_str().to_owned());
        }
        self.reload()
    }

    pub fn reload(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let raw = std::fs::read_to_string(path).ok()?;
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty() {
            return None;
        }
        let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if let Ok(mut guard) = self.cached.write() {
            *guard = Some(CachedToken {
                mtime,
                value: Zeroizing::new(trimmed.clone()),
            });
        }
        Some(trimmed)
    }
}

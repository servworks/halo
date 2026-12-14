//! Shared generic protocol DTOs, plugin manifests, errors, routes, and design tokens for halo.

pub mod plugin;
pub mod routes;
pub mod tokens;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

pub use plugin::{
    ExternalPluginDiscovery, ExternalViewKind, PluginActionField, PluginActionSpec, PluginCommand,
    PluginKind, PluginManifest, PluginNavItem, PluginsListResponse,
};

/// Normalizes a plugin/app identifier (handling legacy Servworks aliases).
pub fn normalize_plugin_id(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "status" => "info".to_owned(),
        "id" => "gate".to_owned(),
        "git" => "veco".to_owned(),
        other => other.to_owned(),
    }
}

/// Validates that a plugin identifier is a lowercase ASCII slug (`[a-z0-9][a-z0-9_-]{0,31}`).
pub fn is_valid_plugin_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
}

/// Returns the default admin role name for a plugin ID (e.g. `silo` -> `silo_admin`).
pub fn admin_role_for(plugin_id: &str) -> String {
    format!("{}_admin", normalize_plugin_id(plugin_id))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub user: Option<String>,
    #[serde(default)]
    pub roles: BTreeSet<String>,
}

impl Identity {
    pub fn signed_in(&self) -> bool {
        self.user.as_deref().is_some_and(|u| !u.is_empty())
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.signed_in() && (self.roles.contains("admin") || self.roles.contains(role))
    }

    pub fn is_admin_for(&self, plugin_id: &str) -> bool {
        if !self.signed_in() {
            return false;
        }
        if self.roles.contains("admin") || self.roles.contains(&admin_role_for(plugin_id)) {
            return true;
        }
        match normalize_plugin_id(plugin_id).as_str() {
            "silo" => self.roles.contains("consoleAdmin"),
            "bank" => self.roles.contains("cache_admin"),
            "cast" => self.roles.contains("build_admin"),
            "info" => self.roles.contains("status_admin"),
            "gate" => self.roles.contains("id_admin") || self.roles.contains("idm_admins"),
            _ => false,
        }
    }

    pub fn can_write_silo(&self) -> bool {
        self.is_admin_for("silo") || (self.signed_in() && self.roles.contains("readwrite"))
    }

    pub fn can_read_silo(&self) -> bool {
        self.can_write_silo() || (self.signed_in() && self.roles.contains("readonly"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusTone {
    Ok,
    Warn,
    Fail,
    None,
}

impl StatusTone {
    pub const fn css_class(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "fail",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlashKind {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flash {
    pub kind: FlashKind,
    pub message: String,
}

impl Flash {
    pub fn info(message: impl Into<String>) -> Self {
        Self {
            kind: FlashKind::Info,
            message: message.into(),
        }
    }

    pub fn success(message: impl Into<String>) -> Self {
        Self {
            kind: FlashKind::Success,
            message: message.into(),
        }
    }

    pub fn warn(message: impl Into<String>) -> Self {
        Self {
            kind: FlashKind::Warn,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            kind: FlashKind::Error,
            message: message.into(),
        }
    }
}

/// Error envelope matching `oath::observability::ErrorEnvelope`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default = "default_status_code")]
    pub status: u16,
}

const fn default_status_code() -> u16 {
    500
}

impl UiError {
    pub fn new(status: u16, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            detail: None,
            status,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, "bad_request", message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(401, "unauthorized", message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, "forbidden", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, "not_found", message)
    }

    pub fn upstream(message: impl Into<String>) -> Self {
        Self::new(502, "upstream_error", message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, "internal_error", message)
    }
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for UiError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorEnvelope {
    pub error: UiError,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageMeta {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_at: Option<i64>,
    #[serde(default)]
    pub cached: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BffResponse<T> {
    pub data: T,
    #[serde(default)]
    pub meta: PageMeta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash: Option<Flash>,
}

impl<T> BffResponse<T> {
    pub fn ok(data: T) -> Self {
        Self {
            data,
            meta: PageMeta::default(),
            flash: None,
        }
    }

    pub fn with_flash(mut self, flash: Flash) -> Self {
        self.flash = Some(flash);
        self
    }

    pub fn with_meta(mut self, meta: PageMeta) -> Self {
        self.meta = meta;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub app: String,
    pub identity: Identity,
    pub is_admin: bool,
    pub csrf_token: String,
    pub login_url: String,
    pub sign_out_url: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshKeyItem {
    pub id: String,
    pub title: String,
    pub fingerprint: String,
    #[serde(default)]
    pub key_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSshKeyReq {
    pub title: String,
    pub public_key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadyzInfo {
    pub status: String,
    pub service: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub checks: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LanguageShare {
    pub name: String,
    pub bytes: u64,
    pub percent: f64,
    pub color: String,
}

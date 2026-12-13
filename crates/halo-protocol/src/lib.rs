//! Shared DTOs, action commands, errors, routes, and design tokens for halo.

pub mod bank;
pub mod cast;
pub mod gate;
pub mod info;
pub mod routes;
pub mod silo;
pub mod tokens;
pub mod veco;
pub mod warp;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppKind {
    Info,
    Silo,
    Bank,
    Cast,
    Warp,
    Gate,
    Veco,
}

impl AppKind {
    pub const ALL: [AppKind; 7] = [
        AppKind::Warp,
        AppKind::Veco,
        AppKind::Cast,
        AppKind::Bank,
        AppKind::Silo,
        AppKind::Gate,
        AppKind::Info,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Silo => "silo",
            Self::Bank => "bank",
            Self::Cast => "cast",
            Self::Warp => "warp",
            Self::Gate => "gate",
            Self::Veco => "veco",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Silo => "silo",
            Self::Bank => "bank",
            Self::Cast => "cast",
            Self::Warp => "warp",
            Self::Gate => "gate",
            Self::Veco => "veco",
        }
    }

    pub const fn admin_role(self) -> &'static str {
        match self {
            Self::Info => "info_admin",
            Self::Silo => "silo_admin",
            Self::Bank => "bank_admin",
            Self::Cast => "cast_admin",
            Self::Warp => "warp_admin",
            Self::Gate => "gate_admin",
            Self::Veco => "veco_admin",
        }
    }

    pub const fn default_icon(self) -> &'static str {
        match self {
            Self::Info => "server",
            Self::Silo => "box",
            Self::Bank => "database",
            Self::Cast => "builds",
            Self::Warp => "globe",
            Self::Gate => "user",
            Self::Veco => "repo",
        }
    }
}

impl fmt::Display for AppKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AppKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "info" | "status" => Ok(Self::Info),
            "silo" => Ok(Self::Silo),
            "bank" => Ok(Self::Bank),
            "cast" => Ok(Self::Cast),
            "warp" => Ok(Self::Warp),
            "gate" | "id" => Ok(Self::Gate),
            "veco" | "git" => Ok(Self::Veco),
            other => Err(format!("unknown halo app: {other}")),
        }
    }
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

    pub fn is_admin_for(&self, app: AppKind) -> bool {
        self.has_role(app.admin_role())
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
    pub app: AppKind,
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

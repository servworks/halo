//! BFF error handling mapping cleanly to `halo_protocol::ErrorEnvelope`.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use halo_protocol::{ErrorEnvelope, UiError};

#[derive(Debug)]
pub struct BffError(pub UiError);

impl BffError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self(UiError::bad_request(msg))
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self(UiError::unauthorized(msg))
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self(UiError::forbidden(msg))
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self(UiError::not_found(msg))
    }

    pub fn upstream(msg: impl Into<String>) -> Self {
        Self(UiError::upstream(msg))
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self(UiError::internal(msg))
    }

    /// Parses an upstream JSON error body (`ErrorEnvelope` or `{ error, message }`) cleanly.
    pub fn from_upstream_response(status: StatusCode, body: &str) -> Self {
        let code_num = status.as_u16();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
            if let Some(err_obj) = val.get("error").and_then(|v| v.as_object()) {
                let code = err_obj
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("upstream_error");
                let msg = err_obj
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("upstream request failed");
                let mut ui = UiError::new(code_num, code, msg);
                if let Some(detail) = err_obj.get("detail").and_then(|v| v.as_str()) {
                    ui = ui.with_detail(detail);
                }
                return Self(ui);
            }
            if let Some(msg) = val
                .get("message")
                .or_else(|| val.get("error"))
                .and_then(|v| v.as_str())
            {
                return Self(UiError::new(code_num, "upstream_error", msg));
            }
        }
        let trimmed = body.trim();
        let msg = if trimmed.is_empty() {
            format!("upstream returned HTTP {code_num}")
        } else {
            trimmed.chars().take(240).collect()
        };
        Self(UiError::new(code_num, "upstream_error", msg))
    }
}

impl From<UiError> for BffError {
    fn from(value: UiError) -> Self {
        Self(value)
    }
}

impl From<anyhow::Error> for BffError {
    fn from(value: anyhow::Error) -> Self {
        Self(UiError::internal(format!("{value:#}")))
    }
}

impl IntoResponse for BffError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(ErrorEnvelope { error: self.0 })).into_response()
    }
}

pub type BffResult<T> = Result<T, BffError>;

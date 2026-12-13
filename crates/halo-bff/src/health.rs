//! Health, dynamic plugin readiness (`oath::observability::ReadyzResponse`), and direct-loopback `/metrics`.

use crate::AppState;
use axum::{
    Json,
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use oath::observability::{ReadyzResponse, is_direct_loopback};
use serde_json::json;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub async fn healthz(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "status": "ok",
        "service": "halo",
        "app": state.config.app.as_str(),
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

pub async fn readyz(State(state): State<Arc<AppState>>) -> (StatusCode, Json<ReadyzResponse>) {
    let mut checks = BTreeMap::new();
    checks.insert("app".to_owned(), "ok".to_owned());
    checks.insert(
        "assets".to_owned(),
        if state.assets.dist_dir.is_some() {
            "ok".to_owned()
        } else {
            "missing".to_owned()
        },
    );
    if let Some(plugin) = state.registry.get(&state.config.app) {
        let (k, v) = plugin.readiness().await;
        checks.insert(format!("plugin:{k}"), v);
    }
    for (k, v) in state.external.readiness_checks().await {
        checks.insert(k, v);
    }
    let (ready, resp) = ReadyzResponse::new("halo", env!("CARGO_PKG_VERSION"), checks);
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(resp))
}

pub async fn metrics(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if !is_direct_loopback(Some(peer.ip()), &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let reqs = state.requests_total.load(Ordering::Relaxed);
    let body = format!(
        "# HELP halo_requests_total Total BFF HTTP requests served.\n\
         # TYPE halo_requests_total counter\n\
         halo_requests_total{{app=\"{}\"}} {reqs}\n",
        state.config.app.as_str()
    );
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

//! Halo Axum BFF server library exposing `/bff/v1/*`, OIDC, health, and static WASM assets.

pub mod auth;
pub mod cache;
pub mod clients;
pub mod config;
pub mod error;
pub mod health;
pub mod routes;
pub mod static_assets;

use auth::{
    CsrfManager, OidcManager, oidc_auth_handler, oidc_callback_handler, oidc_sign_out_handler,
    oidc_start_handler,
};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Request, State},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use cache::{BffCache, TokenFileLoader};
use clients::{
    bank::BankBackend, cast::CastBackend, gate::GateBackend, info::InfoBackend, silo::SiloBackend,
    veco::VecoBackend, warp::WarpBackend,
};
use config::HaloConfig;
use static_assets::{StaticAssets, serve_asset, serve_css, serve_spa_shell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;

pub struct AppState {
    pub config: HaloConfig,
    pub oidc: Option<Arc<OidcManager>>,
    pub csrf: CsrfManager,
    pub assets: StaticAssets,
    pub cache: BffCache,
    pub requests_total: AtomicU64,
    pub info: InfoBackend,
    pub silo: SiloBackend,
    pub bank: BankBackend,
    pub cast: CastBackend,
    pub warp: WarpBackend,
    pub gate: GateBackend,
    pub veco: VecoBackend,
}

impl AppState {
    pub fn build(config: HaloConfig) -> anyhow::Result<Arc<Self>> {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;

        let kanidm_http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .danger_accept_invalid_certs(config.kanidm_insecure_tls)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;

        let oidc = config
            .oidc
            .clone()
            .map(|c| Arc::new(OidcManager::new(c, http.clone())));
        let secure_cookies = oidc
            .as_deref()
            .map(|o| o.secure())
            .unwrap_or_else(|| config.public_origin.starts_with("https://"));
        let csrf_seed = config.oidc.as_ref().map(|o| o.cookie_secret.as_str());
        let csrf = CsrfManager::new(
            format!("halo_{}_csrf", config.app.as_str()),
            csrf_seed,
            secure_cookies,
        );
        let cache = BffCache::new(Duration::from_secs(config.cache_ttl_secs.max(1)), 512);
        let assets = StaticAssets::load(config.resolved_assets_dir());

        let info = InfoBackend::new(
            config.status_data_dir.clone(),
            config.dump_dir.clone(),
            cache.clone(),
        );
        let silo = SiloBackend::new(
            http.clone(),
            config.silo_control_url.clone(),
            config.silo_s3_url.clone(),
            config.silo_public_s3_url.clone(),
            config.silo_region.clone(),
            TokenFileLoader::new(config.silo_token_file.clone()),
            cache.clone(),
        );
        let bank = BankBackend::new(
            http.clone(),
            config.bank_url.clone(),
            config.bank_host.clone(),
            TokenFileLoader::new(config.bank_token_file.clone()),
            config.bank_pins_db.clone(),
            config.bank_legacy_pins_json.clone(),
            cache.clone(),
        );
        let cast = CastBackend::new(
            http.clone(),
            config.cast_url.clone(),
            TokenFileLoader::new(config.cast_token_file.clone()),
            cache.clone(),
        );
        let warp = WarpBackend::new(
            http.clone(),
            config.warp_control_url.clone(),
            config.warp_admin_url.clone(),
            TokenFileLoader::new(config.warp_service_secret_file.clone()),
            TokenFileLoader::new(config.warp_token_file.clone()),
            config.warp_sqlite_path.clone(),
            config.warp_edge_domain.clone(),
            config.warp_recordings_dir.clone(),
            cache.clone(),
        );
        let gate = GateBackend::new(
            http.clone(),
            kanidm_http,
            config.gate_url.clone(),
            config.kanidm_url.clone(),
            TokenFileLoader::new(config.gate_token_file.clone()),
            TokenFileLoader::new(config.kanidm_token_file.clone()),
            config.public_origin.clone(),
            cache.clone(),
        );
        let veco = VecoBackend::new(
            http,
            config.veco_socket.clone(),
            config.veco_url.clone(),
            TokenFileLoader::new(config.veco_token_file.clone()),
            TokenFileLoader::new(config.proxy_secret_file.clone()),
            cache.clone(),
        );

        Ok(Arc::new(Self {
            config,
            oidc,
            csrf,
            assets,
            cache,
            requests_total: AtomicU64::new(0),
            info,
            silo,
            bank,
            cast,
            warp,
            gate,
            veco,
        }))
    }
}

/// Builds the complete Axum router with OIDC, health, `/bff/v1/*`, assets, and SPA shell fallback.
pub fn build_router(state: Arc<AppState>) -> Router {
    let prefix = state
        .oidc
        .as_deref()
        .map(|o| o.prefix().to_owned())
        .unwrap_or_else(|| "/oauth2".to_owned());

    Router::new()
        .route("/healthz", get(health::healthz))
        .route("/health", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .route("/metrics", get(health::metrics))
        .route(&format!("{prefix}/auth"), get(oidc_auth_handler))
        .route(&format!("{prefix}/start"), get(oidc_start_handler))
        .route(&format!("{prefix}/callback"), get(oidc_callback_handler))
        .route(
            &format!("{prefix}/sign_out"),
            get(oidc_sign_out_handler).post(oidc_sign_out_handler),
        )
        .route("/assets/halo.css", get(serve_css))
        .route("/assets/{*path}", get(serve_asset))
        .merge(routes::bff_router())
        .fallback(get(serve_spa_shell))
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            count_requests,
        ))
        .with_state(state)
}

async fn count_requests(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    state.requests_total.fetch_add(1, Ordering::Relaxed);
    next.run(req).await
}

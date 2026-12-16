//! Generic Halo Axum BFF host mounting compiled `HaloBffPlugin`s and runtime external HTTP/UDS plugins.

pub mod auth;
pub mod config;
pub mod external;
pub mod health;
pub mod registry;
pub mod routes;
pub mod static_assets;

use auth::{
    CsrfManager, HaloHostAuth, OidcManager, oidc_auth_handler, oidc_callback_handler,
    oidc_sign_out_handler, oidc_start_handler,
};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Request, State},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use config::{HaloConfig, RunMode};
use external::ExternalPluginManager;
use halo_plugin::bff::{BffCache, BffHost};
use halo_protocol::PluginManifest;
use registry::PluginRegistry;
use static_assets::{StaticAssets, serve_asset, serve_css, serve_spa_shell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;

pub struct AppState {
    pub config: HaloConfig,
    pub oidc: Option<Arc<OidcManager>>,
    pub csrf: Arc<CsrfManager>,
    pub assets: StaticAssets,
    pub host: Arc<BffHost>,
    pub registry: PluginRegistry,
    pub external: ExternalPluginManager,
    pub requests_total: AtomicU64,
}

impl AppState {
    pub fn build(config: HaloConfig) -> anyhow::Result<Arc<Self>> {
        let registry = PluginRegistry::from_env_defaults()?;
        Self::build_with_registry(config, registry)
    }

    pub fn build_with_registry(
        config: HaloConfig,
        registry: PluginRegistry,
    ) -> anyhow::Result<Arc<Self>> {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;

        let oidc = config
            .oidc
            .clone()
            .map(|c| Arc::new(OidcManager::new(c, http.clone())));
        let secure_cookies = config.public_origin.starts_with("https://");
        let csrf = Arc::new(CsrfManager::new(
            format!("_{}_csrf", config.app),
            config.oidc.as_ref().map(|o| o.cookie_secret.as_str()),
            secure_cookies,
        ));
        let assets = StaticAssets::load(config.resolved_assets_dir(), &config.app);
        let cache = BffCache::new(Duration::from_secs(config.cache_ttl_secs.max(1)), 512);

        let host_auth = Arc::new(HaloHostAuth::new(
            config.clone(),
            oidc.clone(),
            csrf.clone(),
        ));
        let host = Arc::new(BffHost {
            app_id: config.app.clone(),
            mode_is_fixture: config.mode == RunMode::Fixture,
            http: http.clone(),
            cache,
            auth: host_auth,
        });

        let external = ExternalPluginManager::new(http, config.external_plugins.clone())?;

        Ok(Arc::new(Self {
            config,
            oidc,
            csrf,
            assets,
            host,
            registry,
            external,
            requests_total: AtomicU64::new(0),
        }))
    }

    pub fn active_manifest(&self) -> Option<PluginManifest> {
        self.registry
            .get(&self.config.app)
            .map(|p| p.manifest())
            .or_else(|| self.external.get_manifest(&self.config.app))
    }
}

/// Builds the Axum router mounting core OIDC/health/assets/external-proxy routes plus all compiled plugins.
pub fn build_router(state: Arc<AppState>) -> anyhow::Result<Router> {
    let prefix = state
        .oidc
        .as_deref()
        .map(|o| o.prefix().to_owned())
        .unwrap_or_else(|| "/oauth2".to_owned());

    let mut plugin_routers = Router::new();
    if let Some(active) = state.registry.get(&state.config.app) {
        let sub = active.router(state.host.clone())?;
        plugin_routers = plugin_routers.merge(sub);
    }

    let core = Router::new();
    #[cfg(feature = "plugin-gate")]
    let core = if state.config.app == "gate" {
        [
            "login",
            "authorize",
            "cli",
            "reset",
            "profile",
            "logout",
            "signed-out",
        ]
        .into_iter()
        .fold(core, |r, page| {
            r.route(&format!("/auth/{page}"), get(static_assets::gate_identity))
        })
    } else {
        core
    };
    let core = core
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
        .merge(routes::core_bff_router())
        .fallback(get(serve_spa_shell))
        .with_state(state.clone());

    Ok(core
        .merge(plugin_routers)
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(state, count_requests)))
}

async fn count_requests(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    state.requests_total.fetch_add(1, Ordering::Relaxed);
    next.run(req).await
}

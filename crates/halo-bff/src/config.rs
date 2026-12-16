//! Generic Halo host configuration (CLI args, env vars, `$CREDENTIALS_DIRECTORY`, and external plugins).

use crate::external::{ExternalPluginSpec, load_external_specs_from_dir};
use anyhow::{Context, bail};
use halo_plugin::bff::{env_cred_or_path, env_path, env_str};
use halo_protocol::{is_valid_plugin_id, normalize_plugin_id};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    Live,
    Fixture,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub cookie_secret: String,
    pub redirect_url: String,
    pub prefix: String,
    pub cookie_name: String,
    pub groups_claim: String,
    pub session_ttl_sec: u64,
    pub scope: String,
    pub sign_out_url: String,
    pub allowed_logout_hosts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HaloConfig {
    pub app: String,
    pub listen: SocketAddr,
    pub mode: RunMode,
    pub assets_dir: Option<PathBuf>,
    pub public_origin: String,
    pub alias_origins: Vec<String>,
    pub cache_ttl_secs: u64,
    pub dev_user: Option<String>,
    pub dev_roles: Vec<String>,
    pub trust_proxy_headers: bool,
    pub oidc: Option<OidcConfig>,
    pub proxy_secret_file: Option<PathBuf>,
    pub plugins_dir: Option<PathBuf>,
    pub external_plugins: Vec<ExternalPluginSpec>,
}

impl HaloConfig {
    pub fn default_for(app: impl Into<String>, listen: SocketAddr) -> Self {
        let app_id = normalize_plugin_id(&app.into());
        Self {
            public_origin: format!("https://{app_id}.bresilla.com"),
            app: app_id,
            listen,
            mode: RunMode::Live,
            assets_dir: None,
            alias_origins: Vec::new(),
            cache_ttl_secs: 15,
            dev_user: None,
            dev_roles: Vec::new(),
            trust_proxy_headers: false,
            oidc: None,
            proxy_secret_file: None,
            plugins_dir: None,
            external_plugins: Vec::new(),
        }
    }

    /// Loads host config defaults overlaid with environment variables, CLI specs, and `$CREDENTIALS_DIRECTORY`.
    pub fn from_env(
        app: impl Into<String>,
        listen: SocketAddr,
        assets_dir: Option<PathBuf>,
        cli_plugins: &[String],
        cli_plugins_dir: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let mut cfg = Self::default_for(app, listen);
        cfg.assets_dir = assets_dir.or_else(|| env_path("HALO_ASSETS_DIR"));
        if let Some(m) = env_str("HALO_MODE") {
            cfg.mode = match m.as_str() {
                "fixture" => RunMode::Fixture,
                "live" => RunMode::Live,
                other => bail!("invalid HALO_MODE: {other}"),
            };
        }
        if let Some(v) = env_str("HALO_PUBLIC_ORIGIN") {
            cfg.public_origin = v.trim_end_matches('/').to_owned();
        }
        if let Some(v) = env_str("HALO_ALIAS_ORIGINS") {
            cfg.alias_origins = v
                .split(',')
                .map(|s| s.trim().trim_end_matches('/').to_owned())
                .filter(|s| !s.is_empty())
                .collect();
        }
        if let Some(v) = env_str("HALO_CACHE_TTL_SECS")
            && let Ok(secs) = v.parse::<u64>()
        {
            cfg.cache_ttl_secs = secs;
        }
        cfg.dev_user = env_str("HALO_DEV_USER");
        if let Some(v) = env_str("HALO_DEV_ROLES") {
            cfg.dev_roles = v
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
        }
        cfg.trust_proxy_headers = env_str("HALO_TRUST_PROXY_HEADERS")
            .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"));
        cfg.proxy_secret_file = env_cred_or_path("HALO_PROXY_SECRET_FILE", "proxy-secret");

        cfg.plugins_dir = cli_plugins_dir.or_else(|| env_path("HALO_PLUGINS_DIR"));
        if let Some(dir) = &cfg.plugins_dir {
            cfg.external_plugins
                .extend(load_external_specs_from_dir(dir)?);
        }
        if let Some(raw_env) = env_str("HALO_PLUGINS") {
            for item in raw_env.split(',').filter(|s| !s.trim().is_empty()) {
                cfg.external_plugins
                    .push(ExternalPluginSpec::parse_spec(item)?);
            }
        }
        for item in cli_plugins {
            cfg.external_plugins
                .push(ExternalPluginSpec::parse_spec(item)?);
        }

        cfg.oidc = load_oidc_from_env(&cfg.app)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if !is_valid_plugin_id(&self.app) {
            bail!("invalid halo app/plugin id: {}", self.app);
        }
        if let Some(oidc) = &self.oidc {
            if oidc.client_secret.is_empty() || oidc.cookie_secret.len() < 16 {
                bail!("OIDC client_secret and cookie_secret (>=16 chars) are required");
            }
            if !oidc.prefix.starts_with('/') {
                bail!("OIDC prefix must start with '/'");
            }
        }
        Ok(())
    }

    pub fn resolved_assets_dir(&self) -> Option<PathBuf> {
        if let Some(dir) = &self.assets_dir
            && dir.is_dir()
        {
            return Some(dir.clone());
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(share) = exe
                .parent()
                .and_then(|p| p.parent())
                .map(|p| p.join("share/halo/dist"))
            && share.is_dir()
        {
            return Some(share);
        }
        let local = PathBuf::from("dist");
        if local.is_dir() {
            return Some(local);
        }
        None
    }
}

fn parse_env_file(path: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read env file {}", path.display()))?;
    let mut out = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_owned();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_owned();
            if !key.is_empty() {
                out.insert(key, val);
            }
        }
    }
    Ok(out)
}

fn load_oidc_from_env(site: &str) -> anyhow::Result<Option<OidcConfig>> {
    let (Some(issuer), Some(client_id), Some(redirect_url)) = (
        env_str("OIDC_ISSUER"),
        env_str("OIDC_CLIENT_ID"),
        env_str("OIDC_REDIRECT_URL"),
    ) else {
        return Ok(None);
    };

    let file_vars = if let Some(p) = env_cred_or_path("OIDC_ENV_FILE", "oidc-env") {
        parse_env_file(&p)?
    } else {
        BTreeMap::new()
    };

    let client_secret = env_str("OIDC_CLIENT_SECRET")
        .or_else(|| file_vars.get("OAUTH2_PROXY_CLIENT_SECRET").cloned())
        .or_else(|| file_vars.get("OIDC_CLIENT_SECRET").cloned())
        .unwrap_or_default();
    let cookie_secret = env_str("OIDC_COOKIE_SECRET")
        .or_else(|| file_vars.get("OAUTH2_PROXY_COOKIE_SECRET").cloned())
        .or_else(|| file_vars.get("OIDC_COOKIE_SECRET").cloned())
        .unwrap_or_default();

    let raw_prefix = env_str("OIDC_PREFIX").unwrap_or_else(|| "/oauth2".to_owned());
    let prefix = format!("/{}", raw_prefix.trim_matches('/'));
    let session_ttl_sec = env_str("OIDC_SESSION_TTL_SEC")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v >= 60)
        .unwrap_or(86_400);
    let sign_out_url = env_str("OIDC_SIGN_OUT_URL")
        .unwrap_or_else(|| "https://gate.bresilla.com/auth/logout".to_owned());
    let allowed_logout_hosts = env_str("OIDC_ALLOWED_LOGOUT_HOSTS")
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_else(|| vec!["gate.bresilla.com".to_owned()]);

    Ok(Some(OidcConfig {
        issuer: issuer.trim_end_matches('/').to_owned(),
        client_id,
        client_secret,
        cookie_secret,
        redirect_url,
        prefix,
        cookie_name: env_str("OIDC_COOKIE_NAME").unwrap_or_else(|| format!("_{site}_login")),
        groups_claim: env_str("OIDC_GROUPS_CLAIM").unwrap_or_else(|| format!("{site}_role")),
        session_ttl_sec,
        scope: env_str("OIDC_SCOPE").unwrap_or_else(|| "openid email profile".to_owned()),
        sign_out_url,
        allowed_logout_hosts,
    }))
}

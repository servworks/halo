//! Configuration loading from CLI args, environment variables, TOML, and systemd credentials.

use anyhow::{Context, bail};
use halo_protocol::AppKind;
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
    pub app: AppKind,
    pub listen: SocketAddr,
    pub mode: RunMode,
    pub assets_dir: Option<PathBuf>,
    pub public_origin: String,
    pub alias_origins: Vec<String>,
    pub cache_ttl_secs: u64,
    pub dev_user: Option<String>,
    pub dev_roles: Vec<String>,
    pub oidc: Option<OidcConfig>,
    pub proxy_secret_file: Option<PathBuf>,

    // info
    pub status_data_dir: PathBuf,
    pub dump_dir: PathBuf,

    // silo
    pub silo_control_url: String,
    pub silo_s3_url: String,
    pub silo_public_s3_url: Option<String>,
    pub silo_region: String,
    pub silo_token_file: Option<PathBuf>,

    // bank
    pub bank_url: String,
    pub bank_host: Option<String>,
    pub bank_token_file: Option<PathBuf>,
    pub bank_pins_db: Option<PathBuf>,
    pub bank_legacy_pins_json: Option<PathBuf>,

    // cast
    pub cast_url: String,
    pub cast_token_file: Option<PathBuf>,

    // warp
    pub warp_control_url: String,
    pub warp_admin_url: String,
    pub warp_service_secret_file: Option<PathBuf>,
    pub warp_sqlite_path: Option<PathBuf>,
    pub warp_token_file: Option<PathBuf>,
    pub warp_edge_domain: String,
    pub warp_recordings_dir: Option<PathBuf>,

    // gate
    pub gate_url: String,
    pub gate_token_file: Option<PathBuf>,
    pub kanidm_url: String,
    pub kanidm_token_file: Option<PathBuf>,
    pub kanidm_insecure_tls: bool,

    // veco
    pub veco_socket: Option<PathBuf>,
    pub veco_url: Option<String>,
    pub veco_token_file: Option<PathBuf>,
}

impl HaloConfig {
    pub fn default_for(app: AppKind, listen: SocketAddr) -> Self {
        Self {
            app,
            listen,
            mode: RunMode::Live,
            assets_dir: None,
            public_origin: format!("https://{}.bresilla.com", app.as_str()),
            alias_origins: Vec::new(),
            cache_ttl_secs: 3,
            dev_user: None,
            dev_roles: Vec::new(),
            oidc: None,
            proxy_secret_file: None,
            status_data_dir: PathBuf::from("/var/lib/status"),
            dump_dir: PathBuf::from("/var/lib/dump"),
            silo_control_url: "http://127.0.0.1:9001".to_owned(),
            silo_s3_url: "http://127.0.0.1:9000".to_owned(),
            silo_public_s3_url: None,
            silo_region: "us-east-1".to_owned(),
            silo_token_file: None,
            bank_url: "http://127.0.0.1:8081".to_owned(),
            bank_host: None,
            bank_token_file: None,
            bank_pins_db: None,
            bank_legacy_pins_json: None,
            cast_url: "http://127.0.0.1:8090".to_owned(),
            cast_token_file: None,
            warp_control_url: "http://127.0.0.1:9090".to_owned(),
            warp_admin_url: "http://127.0.0.1:9091".to_owned(),
            warp_service_secret_file: None,
            warp_sqlite_path: None,
            warp_token_file: None,
            warp_edge_domain: "edge.bresilla.com".to_owned(),
            warp_recordings_dir: None,
            gate_url: "http://127.0.0.1:8443".to_owned(),
            gate_token_file: None,
            kanidm_url: "https://127.0.0.1:18443".to_owned(),
            kanidm_token_file: None,
            kanidm_insecure_tls: false,
            veco_socket: Some(PathBuf::from("/var/lib/veco/veco.sock")),
            veco_url: None,
            veco_token_file: None,
        }
    }

    /// Loads config defaults overlaid with environment variables and `$CREDENTIALS_DIRECTORY`.
    pub fn from_env(
        app: AppKind,
        listen: SocketAddr,
        assets_dir: Option<PathBuf>,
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
        cfg.proxy_secret_file = env_cred_or_path("HALO_PROXY_SECRET_FILE", "proxy-secret");

        if let Some(p) = env_path("HALO_STATUS_DATA_DIR") {
            cfg.status_data_dir = p;
        }
        if let Some(p) = env_path("HALO_DUMP_DIR") {
            cfg.dump_dir = p;
        }
        if let Some(v) = env_str("SILO_CONTROL_URL") {
            cfg.silo_control_url = v;
        }
        if let Some(v) = env_str("SILO_S3_URL") {
            cfg.silo_s3_url = v;
        }
        cfg.silo_public_s3_url = env_str("SILO_PUBLIC_S3_URL");
        if let Some(v) = env_str("SILO_REGION") {
            cfg.silo_region = v;
        }
        cfg.silo_token_file = env_cred_or_path("SILO_TOKEN_FILE", "silo-token");

        if let Some(v) = env_str("BANK_URL") {
            cfg.bank_url = v;
        }
        cfg.bank_host = env_str("BANK_HOST");
        cfg.bank_token_file = env_cred_or_path("BANK_TOKEN_FILE", "bank-token");
        cfg.bank_pins_db = env_path("BANK_PINS_DB");
        cfg.bank_legacy_pins_json = env_path("BANK_LEGACY_PINS_JSON");

        if let Some(v) = env_str("CAST_URL") {
            cfg.cast_url = v;
        }
        cfg.cast_token_file = env_cred_or_path("CAST_TOKEN_FILE", "cast-token");

        if let Some(v) = env_str("WARP_CONTROL_URL") {
            cfg.warp_control_url = v;
        }
        if let Some(v) = env_str("WARP_ADMIN_URL") {
            cfg.warp_admin_url = v;
        }
        cfg.warp_service_secret_file =
            env_cred_or_path("WARP_SERVICE_SECRET_FILE", "warp-service-secret");
        cfg.warp_sqlite_path = env_path("WARP_SQLITE_PATH");
        cfg.warp_token_file = env_cred_or_path("WARP_TOKEN_FILE", "warp-token");
        if let Some(v) = env_str("WARP_EDGE_DOMAIN") {
            cfg.warp_edge_domain = v;
        }
        cfg.warp_recordings_dir = env_path("WARP_RECORDINGS_DIR");

        if let Some(v) = env_str("GATE_URL") {
            cfg.gate_url = v;
        }
        cfg.gate_token_file = env_cred_or_path("GATE_TOKEN_FILE", "gate-token");
        if let Some(v) = env_str("KANIDM_URL") {
            cfg.kanidm_url = v;
        }
        cfg.kanidm_token_file = env_cred_or_path("KANIDM_TOKEN_FILE", "kanidm-token");
        cfg.kanidm_insecure_tls = env_str("KANIDM_INSECURE_TLS")
            .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"));

        if let Some(p) = env_path("VECO_SOCKET") {
            cfg.veco_socket = Some(p);
        }
        cfg.veco_url = env_str("VECO_URL");
        cfg.veco_token_file = env_cred_or_path("VECO_TOKEN_FILE", "veco-token");

        cfg.oidc = load_oidc_from_env(app.as_str())?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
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

fn env_str(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn env_path(key: &str) -> Option<PathBuf> {
    env_str(key).map(PathBuf::from)
}

fn env_cred_or_path(env_key: &str, cred_name: &str) -> Option<PathBuf> {
    if let Some(p) = env_path(env_key) {
        return Some(p);
    }
    if let Some(dir) = env_path("CREDENTIALS_DIRECTORY") {
        let candidate = dir.join(cred_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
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
        .unwrap_or_else(|| "https://gate.bresilla.com/ui/logout".to_owned());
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

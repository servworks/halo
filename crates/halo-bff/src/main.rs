//! `halo` CLI binary: `halo serve`, `halo check-config`, `halo plugins`, and `halo gen-completions`.

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use halo_bff::config::HaloConfig;
use halo_bff::{AppState, build_router};
use oath::observability::{LogFormat, resolve_log_format};
use std::net::SocketAddr;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "halo", version, about = "Pluggable Servworks web UI and BFF")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start the BFF HTTP server and WASM SPA host for one compiled or external plugin.
    Serve {
        #[arg(long, env = "HALO_APP")]
        app: String,
        #[arg(long, default_value = "127.0.0.1:8090", env = "HALO_LISTEN")]
        listen: SocketAddr,
        #[arg(long, env = "HALO_ASSETS_DIR")]
        assets_dir: Option<PathBuf>,
        /// External plugin endpoint (`http://host:port`, `unix:///path.sock`, or `id=endpoint`).
        #[arg(long = "plugin")]
        plugins: Vec<String>,
        /// Directory of `*.toml` external plugin manifests.
        #[arg(long, env = "HALO_PLUGINS_DIR")]
        plugins_dir: Option<PathBuf>,
    },
    /// Validate environment, credentials, and plugin configuration without starting the server.
    CheckConfig {
        #[arg(long, env = "HALO_APP")]
        app: String,
        #[arg(long, default_value = "127.0.0.1:8090", env = "HALO_LISTEN")]
        listen: SocketAddr,
        #[arg(long, env = "HALO_ASSETS_DIR")]
        assets_dir: Option<PathBuf>,
        #[arg(long = "plugin")]
        plugins: Vec<String>,
        #[arg(long, env = "HALO_PLUGINS_DIR")]
        plugins_dir: Option<PathBuf>,
    },
    /// List all compiled and configured external plugins.
    Plugins {
        #[arg(long = "plugin")]
        plugins: Vec<String>,
        #[arg(long, env = "HALO_PLUGINS_DIR")]
        plugins_dir: Option<PathBuf>,
    },
    /// Generate shell completion script to stdout.
    GenCompletions { shell: Shell },
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("halo_bff=info,tower_http=info"));
    match resolve_log_format("HALO") {
        LogFormat::Json => {
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .json()
                .init();
        }
        LogFormat::Pretty => {
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .compact()
                .init();
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::GenCompletions { shell } => {
            let mut cmd = Cli::command();
            clap_complete::generate(shell, &mut cmd, "halo", &mut std::io::stdout());
            Ok(())
        }
        Command::Plugins {
            plugins,
            plugins_dir,
        } => {
            let cfg = HaloConfig::from_env(
                "info",
                "127.0.0.1:8090".parse().unwrap(),
                None,
                &plugins,
                plugins_dir,
            )?;
            let state = AppState::build(cfg)?;
            state.external.refresh_discovery().await;
            for m in state.registry.manifests() {
                println!("compiled\t{}\t{}\t{}", m.id, m.version, m.description);
            }
            for m in state.external.manifests() {
                println!("external\t{}\t{}\t{}", m.id, m.version, m.description);
            }
            Ok(())
        }
        Command::CheckConfig {
            app,
            listen,
            assets_dir,
            plugins,
            plugins_dir,
        } => {
            let cfg = HaloConfig::from_env(app, listen, assets_dir, &plugins, plugins_dir)?;
            let state = AppState::build(cfg.clone())?;
            let known = state.registry.contains(&cfg.app) || state.external.has_plugin(&cfg.app);
            println!(
                "ok: app={} known={} listen={} mode={:?} oidc={} assets={} plugins={}",
                cfg.app,
                known,
                cfg.listen,
                cfg.mode,
                cfg.oidc.is_some(),
                cfg.resolved_assets_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "none".to_owned()),
                state.registry.manifests().len() + state.external.manifests().len(),
            );
            Ok(())
        }
        Command::Serve {
            app,
            listen,
            assets_dir,
            plugins,
            plugins_dir,
        } => {
            init_tracing();
            let cfg = HaloConfig::from_env(app, listen, assets_dir, &plugins, plugins_dir)?;
            let bind = cfg.listen;
            let app_id = cfg.app.clone();
            let state = AppState::build(cfg)?;
            state.external.refresh_discovery().await;
            let router = build_router(state)?;
            let listener = tokio::net::TcpListener::bind(bind).await?;
            tracing::info!(app = %app_id, %bind, "halo BFF listening");
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown_signal())
            .await?;
            Ok(())
        }
    }
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received");
}

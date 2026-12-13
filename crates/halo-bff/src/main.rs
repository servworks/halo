//! `halo` CLI binary: `halo serve`, `halo check-config`, and `halo gen-completions`.

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use halo_bff::config::HaloConfig;
use halo_bff::{AppState, build_router};
use halo_protocol::AppKind;
use oath::observability::{LogFormat, resolve_log_format};
use std::net::SocketAddr;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "halo", version, about = "Servworks standalone web UI and BFF")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start the BFF HTTP server and WASM SPA host for one Servworks application.
    Serve {
        #[arg(long, env = "HALO_APP")]
        app: AppKind,
        #[arg(long, default_value = "127.0.0.1:8090", env = "HALO_LISTEN")]
        listen: SocketAddr,
        #[arg(long, env = "HALO_ASSETS_DIR")]
        assets_dir: Option<PathBuf>,
    },
    /// Validate environment and credential configuration without starting the server.
    CheckConfig {
        #[arg(long, env = "HALO_APP")]
        app: AppKind,
        #[arg(long, default_value = "127.0.0.1:8090", env = "HALO_LISTEN")]
        listen: SocketAddr,
        #[arg(long, env = "HALO_ASSETS_DIR")]
        assets_dir: Option<PathBuf>,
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
        Command::CheckConfig {
            app,
            listen,
            assets_dir,
        } => {
            let cfg = HaloConfig::from_env(app, listen, assets_dir)?;
            println!(
                "ok: app={} listen={} mode={:?} oidc={} assets={}",
                cfg.app,
                cfg.listen,
                cfg.mode,
                cfg.oidc.is_some(),
                cfg.resolved_assets_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "none".to_owned()),
            );
            Ok(())
        }
        Command::Serve {
            app,
            listen,
            assets_dir,
        } => {
            init_tracing();
            let cfg = HaloConfig::from_env(app, listen, assets_dir)?;
            let bind = cfg.listen;
            let state = AppState::build(cfg)?;
            let router = build_router(state);
            let listener = tokio::net::TcpListener::bind(bind).await?;
            tracing::info!(%app, %bind, "halo BFF listening");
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

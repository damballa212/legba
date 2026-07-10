use discord_ai_admin::{
    app::{AppState, build_router},
    core::{
        config::AppConfig,
        db::{connect_pool, run_migrations},
        errors::AppResult,
        logging::init_tracing,
    },
    interfaces::discord_gateway,
};
use tokio::net::TcpListener;
use tracing::info;

#[tokio::main]
async fn main() -> AppResult<()> {
    dotenvy::dotenv().ok();

    let config = AppConfig::from_env()?;
    init_tracing(&config.rust_log);
    let gateway_enabled = config.discord_gateway_enabled;

    let pool = connect_pool(config.database_url.expose_secret()).await?;
    run_migrations(&pool).await?;
    let addr = config.server_addr();
    let state = AppState::new(config, pool);
    let app = build_router(state.clone());

    let listener = TcpListener::bind(addr).await?;
    info!(%addr, "discord-ai-admin listening");

    if gateway_enabled {
        // The process links both `ring` and `aws-lc-rs` (pulled in by different
        // dependencies), so rustls can't auto-select a default crypto provider —
        // it must be installed explicitly once, before any TLS/WSS connection.
        rustls::crypto::aws_lc_rs::default_provider()
            .install_default()
            .expect("failed to install rustls crypto provider");

        tokio::select! {
            result = axum::serve(listener, app) => result?,
            result = discord_gateway::run(state) => result?,
        }
    } else {
        axum::serve(listener, app).await?;
    }

    Ok(())
}

use discord_ai_admin::{
    app::{AppState, build_router},
    core::{
        config::AppConfig,
        db::{connect_pool, run_migrations},
        errors::AppResult,
        logging::init_tracing,
    },
};
use tokio::net::TcpListener;
use tracing::info;

#[tokio::main]
async fn main() -> AppResult<()> {
    dotenvy::dotenv().ok();

    let config = AppConfig::from_env()?;
    init_tracing(&config.rust_log);

    let pool = connect_pool(config.database_url.expose_secret()).await?;
    run_migrations(&pool).await?;
    let addr = config.server_addr();
    let state = AppState::new(config, pool);
    let app = build_router(state);

    let listener = TcpListener::bind(addr).await?;
    info!(%addr, "discord-ai-admin listening");

    axum::serve(listener, app).await?;
    Ok(())
}

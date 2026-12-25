use legba::{
    app::{AppState, build_router},
    core::{
        config::AppConfig,
        db::{connect_pool, run_migrations},
        errors::AppResult,
        logging::init_tracing,
        telegram::client::TelegramClient,
    },
    interfaces::discord_gateway,
};
use tokio::net::TcpListener;
use tracing::{info, warn};

#[tokio::main]
async fn main() -> AppResult<()> {
    dotenvy::dotenv().ok();

    let config = AppConfig::from_env()?;
    init_tracing(&config.rust_log);
    let gateway_enabled = config.discord_gateway_enabled;
    let telegram_bot_username = fetch_telegram_bot_username(&config).await;

    let pool = connect_pool(config.database_url.expose_secret()).await?;
    run_migrations(&pool).await?;
    let cleanup_pool = pool.clone();
    let retention_days = config.retention_days;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            if legba::core::translation::history::purge_expired(&cleanup_pool, retention_days)
                .await
                .is_err()
            {
                warn!("conversation retention sweep failed");
            }
        }
    });
    let addr = config.server_addr();
    let state = AppState::new(config, pool, telegram_bot_username);
    let app = build_router(state.clone());

    let listener = TcpListener::bind(addr).await?;
    info!(%addr, "legba listening");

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

/// Fetch the Telegram bot's own `@username` once at startup, so the webhook
/// handler can detect `@username <question>` mentions. Best-effort: any
/// failure just disables mention detection rather than blocking startup.
async fn fetch_telegram_bot_username(config: &AppConfig) -> Option<String> {
    let token = config.telegram_bot_token.as_ref()?;
    let client = match TelegramClient::new(token.expose_secret().to_owned()) {
        Ok(client) => client,
        Err(_) => {
            warn!("failed to build Telegram client for getMe");
            return None;
        }
    };

    match client.get_me().await {
        Ok(user) if user.username.is_some() => user.username,
        Ok(_) => {
            warn!("Telegram getMe returned no username; @mention detection disabled");
            None
        }
        Err(_) => {
            warn!("Telegram getMe failed; @mention detection disabled");
            None
        }
    }
}

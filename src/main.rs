use legba::{
    app::{AppState, build_router},
    core::{
        config::AppConfig,
        db::{connect_pool, run_migrations},
        errors::AppResult,
        logging::init_tracing,
        telegram::client::TelegramClient,
    },
    interfaces::{discord_gateway, telegram},
};
use tokio::net::TcpListener;
use tracing::{info, warn};

#[tokio::main]
async fn main() -> AppResult<()> {
    if std::env::var("QUIP_MANAGED").as_deref() != Ok("1") {
        dotenvy::dotenv().ok();
    }
    let args: Vec<_> = std::env::args().skip(1).collect();

    let config = AppConfig::from_env()?;
    if args.is_empty() {
        init_tracing(&config.rust_log);
    }
    // Telegram and HTTP clients may use TLS before the Discord gateway starts.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let gateway_enabled = config.discord_gateway_enabled;
    let polling = config.telegram_bot_token.is_some() && config.telegram_webhook_secret.is_none();

    let pool = connect_pool(config.database_url.expose_secret()).await?;
    run_migrations(&pool).await?;
    if !args.is_empty() {
        return legba::core::link::operator(&pool, &args).await;
    }
    let telegram_bot_username = fetch_telegram_bot_username(&config).await;
    let cleanup_pool = pool.clone();
    let retention_days = config.retention_days;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            if sqlx::query("DELETE FROM quip_invitations WHERE expires_at<=now()")
                .execute(&cleanup_pool)
                .await
                .is_err()
            {
                warn!("Invitation cleanup failed");
            }
            if legba::core::delivery::purge(&cleanup_pool, retention_days)
                .await
                .is_err()
            {
                warn!("delivery retention sweep failed");
            }
            if legba::core::translation::history::purge_expired(&cleanup_pool, retention_days)
                .await
                .is_err()
            {
                warn!("conversation retention sweep failed");
            }
        }
    });
    let addr = config.server_addr();
    let state = AppState::new(config, pool, telegram_bot_username)?;
    let app = build_router(state.clone());

    let listener = TcpListener::bind(addr).await?;
    info!(%addr, "legba listening");

    tokio::select! {
        result = axum::serve(listener, app) => result?,
        result = discord_gateway::run(state.clone()), if gateway_enabled => result?,
        result = telegram::poll(state.clone()), if polling => result?,
    }
    Ok(())
}

/// Fetch the Telegram bot's own `@username` once at startup, so the message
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

use sqlx::{Pool, Postgres};

use crate::core::{config::AppConfig, discord::DiscordClient};

#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub db: Option<Pool<Postgres>>,
    pub discord: DiscordClient,
    /// The Telegram bot's own `@username`, fetched once at startup via `getMe`.
    /// `None` if Telegram isn't configured or the fetch failed — in that case
    /// `@mention` detection in Telegram group chats is simply disabled.
    pub telegram_bot_username: Option<String>,
}

impl AppState {
    pub fn new(
        config: AppConfig,
        db: Pool<Postgres>,
        telegram_bot_username: Option<String>,
    ) -> Self {
        let discord = DiscordClient::new(config.discord_bot_token.expose_secret().to_owned())
            .expect("validated Discord token");

        Self {
            config,
            db: Some(db),
            discord,
            telegram_bot_username,
        }
    }

    pub fn for_tests() -> Self {
        let config = AppConfig::from_pairs([
            ("APP_HOST", "127.0.0.1"),
            ("APP_PORT", "8080"),
            (
                "DATABASE_URL",
                "postgres://postgres:postgres@localhost:5432/discord_ai_admin",
            ),
            ("DISCORD_BOT_TOKEN", "test-token"),
            ("API_ADMIN_TOKEN", "test-admin-token"),
            ("RUST_LOG", "info"),
        ])
        .expect("test config is valid");
        let discord = DiscordClient::new(config.discord_bot_token.expose_secret().to_owned())
            .expect("test Discord token is valid");

        Self {
            config,
            db: None,
            discord,
            telegram_bot_username: None,
        }
    }
}

use sqlx::{Pool, Postgres};

use crate::core::{
    config::AppConfig,
    discord::DiscordClient,
    errors::{AppError, AppResult},
    work::Work,
};

#[derive(Clone)]
pub struct AppState {
    pub work: Work,
    pub config: AppConfig,
    pub db: Option<Pool<Postgres>>,
    pub discord: Option<DiscordClient>,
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
    ) -> AppResult<Self> {
        Self::from_config(config, Some(db), telegram_bot_username)
    }

    fn from_config(
        config: AppConfig,
        db: Option<Pool<Postgres>>,
        telegram_bot_username: Option<String>,
    ) -> AppResult<Self> {
        let discord = config
            .discord_bot_token
            .as_ref()
            .map(|token| DiscordClient::new(token.expose_secret().to_owned()))
            .transpose()?;
        Ok(Self {
            work: Work::default(),
            config,
            db,
            discord,
            telegram_bot_username,
        })
    }

    pub fn discord_client(&self) -> AppResult<&DiscordClient> {
        self.discord
            .as_ref()
            .ok_or_else(|| AppError::Config("Discord is not configured".to_owned()))
    }

    pub fn for_tests() -> Self {
        let config = AppConfig::from_pairs([
            ("APP_HOST", "127.0.0.1"),
            ("APP_PORT", "8080"),
            (
                "DATABASE_URL",
                "postgres://postgres:postgres@localhost:5432/legba",
            ),
            ("DISCORD_BOT_TOKEN", "test-token"),
            (
                "DISCORD_ADMIN_ENABLED",
                if cfg!(feature = "discord-admin") {
                    "true"
                } else {
                    "false"
                },
            ),
            ("API_ADMIN_TOKEN", "test-admin-token"),
            ("RUST_LOG", "info"),
        ])
        .expect("test config is valid");
        Self::for_tests_with_config(config).expect("valid test state")
    }

    pub fn for_tests_with_config(config: AppConfig) -> AppResult<Self> {
        Self::from_config(config, None, None)
    }
}

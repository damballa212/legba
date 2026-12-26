pub mod actions;
pub mod channel_config;
pub mod models;

use std::fmt;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, USER_AGENT};
use tracing::{debug, instrument};

use crate::core::{
    config::SecretString,
    errors::{AppError, AppResult},
};

pub use models::*;

pub const DISCORD_API_BASE: &str = "https://discord.com/api/v10";

#[derive(Clone)]
pub struct DiscordClient {
    http: reqwest::Client,
    base_url: String,
    token: SecretString,
}

impl DiscordClient {
    pub fn new(token: String) -> AppResult<Self> {
        if token.trim().is_empty() {
            return Err(AppError::Config(
                "DISCORD_BOT_TOKEN cannot be empty".to_owned(),
            ));
        }

        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static("legba/0.1"));
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bot {token}")).map_err(|_| {
                AppError::Config("DISCORD_BOT_TOKEN is not a valid header".to_owned())
            })?,
        );

        headers.get_mut(AUTHORIZATION).unwrap().set_sensitive(true);
        let http = reqwest::Client::builder()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .default_headers(headers)
            .timeout(std::time::Duration::from_secs(30))
            .build()?;

        Ok(Self {
            http,
            base_url: DISCORD_API_BASE.to_owned(),
            token: SecretString::new(token),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Get bot user info
    #[instrument(skip_all, name = "discord.get_bot_user")]
    pub async fn get_bot_user(&self) -> AppResult<BotUser> {
        let url = format!("{}/users/@me", self.base_url);
        debug!("fetching bot user info");

        let response = self.http.get(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to get bot user: {} - {}",
                status, body
            )));
        }

        let bot_user = response.json::<BotUser>().await?;
        debug!("bot user fetched");

        Ok(bot_user)
    }

    /// Get guild basic info
    #[instrument(skip_all, name = "discord.get_guild")]
    pub async fn get_guild(&self, guild_id: &str) -> AppResult<Guild> {
        let url = format!("{}/guilds/{}", self.base_url, guild_id);
        debug!("fetching guild info");

        let response = self.http.get(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to get guild: {} - {}",
                status, body
            )));
        }

        let guild = response.json::<Guild>().await?;
        debug!("guild fetched");

        Ok(guild)
    }

    /// Get all channels in a guild
    #[instrument(skip_all, name = "discord.get_channels")]
    pub async fn get_channels(&self, guild_id: &str) -> AppResult<Vec<Channel>> {
        let url = format!("{}/guilds/{}/channels", self.base_url, guild_id);
        debug!("fetching guild channels");

        let response = self.http.get(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to get channels: {} - {}",
                status, body
            )));
        }

        let channels = response.json::<Vec<Channel>>().await?;
        debug!(channel_count = channels.len(), "channels fetched");

        Ok(channels)
    }

    /// Get all roles in a guild
    #[instrument(skip_all, name = "discord.get_roles")]
    pub async fn get_roles(&self, guild_id: &str) -> AppResult<Vec<Role>> {
        let url = format!("{}/guilds/{}/roles", self.base_url, guild_id);
        debug!("fetching guild roles");

        let response = self.http.get(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to get roles: {} - {}",
                status, body
            )));
        }

        let roles = response.json::<Vec<Role>>().await?;
        debug!(role_count = roles.len(), "roles fetched");

        Ok(roles)
    }

    /// Get complete guild structure for analysis
    #[instrument(skip_all, name = "discord.get_guild_structure")]
    pub async fn get_guild_structure(&self, guild_id: &str) -> AppResult<GuildStructure> {
        debug!("fetching complete guild structure");

        let (bot_user, guild, channels, roles) = tokio::try_join!(
            self.get_bot_user(),
            self.get_guild(guild_id),
            self.get_channels(guild_id),
            self.get_roles(guild_id),
        )?;

        let guild_with_data = Guild {
            channels,
            roles,
            ..guild
        };

        let structure = GuildStructure::from_guild(guild_with_data, bot_user.id);

        debug!(
            channels = structure.channels.len(),
            categories = structure.categories.len(),
            roles = structure.roles.len(),
            "guild structure complete"
        );

        Ok(structure)
    }
}

impl fmt::Debug for DiscordClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscordClient")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

#[cfg(all(test, feature = "discord-admin"))]
impl DiscordClient {
    pub(crate) fn mock(base_url: String) -> Self {
        let mut client = Self::new("fixture".into()).unwrap();
        client.base_url = base_url;
        client
    }
}

pub mod channel_config;
mod interactions;

use std::fmt;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::json;
use tracing::{debug, instrument};

use crate::core::errors::{AppError, AppResult};

pub const DISCORD_API_BASE: &str = "https://discord.com/api/v10";

#[derive(Clone)]
pub struct DiscordClient {
    http: reqwest::Client,
    callbacks: reqwest::Client,
    base_url: String,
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
            // Interaction webhooks authenticate with the URL token alone.
            callbacks: reqwest::Client::builder()
                .retry(reqwest::retry::never())
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(10))
                .build()?,
            base_url: DISCORD_API_BASE.to_owned(),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Send a message to a channel, optionally with embeds and as a reply to another message.
    /// Replies never ping the original author (mirrors RedBot's `mention_author=False`).
    #[instrument(skip_all, name = "discord.create_message")]
    pub async fn create_message(
        &self,
        channel_id: &str,
        content: Option<&str>,
        embeds: &[serde_json::Value],
        reply_to_message_id: Option<&str>,
    ) -> AppResult<String> {
        let url = format!("{}/channels/{}/messages", self.base_url, channel_id);
        debug!("creating message");

        let mut payload = json!({});
        if let Some(content) = content {
            payload["content"] = json!(content);
        }
        if !embeds.is_empty() {
            payload["embeds"] = json!(embeds);
        }
        if let Some(reply_to) = reply_to_message_id {
            payload["message_reference"] = json!({
                "message_id": reply_to,
                "fail_if_not_exists": false,
            });
            payload["allowed_mentions"] = json!({
                "parse": [],
                "replied_user": false,
            });
        }

        let response = self.http.post(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            return Err(AppError::Discord(format!(
                "failed to create message: {status}"
            )));
        }

        let message: serde_json::Value = response.json().await?;
        let id = message["id"]
            .as_str()
            .ok_or_else(|| AppError::Discord("missing message id in response".to_owned()))?
            .to_owned();

        debug!("message created");
        Ok(id)
    }
}

impl fmt::Debug for DiscordClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscordClient")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

use serde_json::json;
use tracing::{debug, instrument};

use crate::core::{
    discord::DiscordClient,
    errors::{AppError, AppResult},
};

// Keep an omitted overwrite list distinct from a confirmed empty one.
#[derive(serde::Deserialize)]
pub(crate) struct PlanChannel {
    pub id: String,
    guild_id: Option<String>,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: super::ChannelType,
    pub parent_id: Option<String>,
    pub topic: Option<String>,
    pub permission_overwrites: Option<Vec<super::PermissionOverwrite>>,
}

impl DiscordClient {
    pub(crate) async fn check_member(&self, guild_id: &str, user_id: &str) -> AppResult<()> {
        let url = format!("{}/guilds/{guild_id}/members/{user_id}", self.base_url);
        let member: serde_json::Value = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if member["user"]["id"].as_str() != Some(user_id) {
            return Err(AppError::Validation("Unexpected guild member".into()));
        }
        Ok(())
    }

    pub(crate) async fn plan_channels(&self, guild_id: &str) -> AppResult<Vec<PlanChannel>> {
        let url = format!("{}/guilds/{guild_id}/channels", self.base_url);
        let channels: Vec<PlanChannel> = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if channels
            .iter()
            .any(|c| c.guild_id.as_deref().is_some_and(|id| id != guild_id))
        {
            return Err(AppError::Validation("Unexpected channel guild".into()));
        }
        Ok(channels)
    }

    /// Create a category channel
    #[instrument(skip_all, name = "discord.create_category")]
    pub async fn create_category(
        &self,
        guild_id: &str,
        name: &str,
        position: Option<i32>,
    ) -> AppResult<String> {
        let url = format!("{}/guilds/{}/channels", self.base_url, guild_id);
        debug!("creating category");

        let mut payload = json!({
            "name": name,
            "type": 4, // Category type
        });

        if let Some(pos) = position {
            payload["position"] = json!(pos);
        }

        let response = self.http.post(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to create category: {} - {}",
                status, body
            )));
        }

        let channel: serde_json::Value = response.json().await?;
        let id = channel["id"]
            .as_str()
            .ok_or_else(|| AppError::Discord("missing channel id in response".to_owned()))?
            .to_owned();

        debug!("category created");
        Ok(id)
    }

    /// Create a text channel
    #[instrument(skip_all, name = "discord.create_text_channel")]
    pub async fn create_text_channel(
        &self,
        guild_id: &str,
        name: &str,
        category_id: &str,
        topic: Option<&str>,
        position: Option<i32>,
    ) -> AppResult<String> {
        let url = format!("{}/guilds/{}/channels", self.base_url, guild_id);
        debug!("creating text channel");

        let mut payload = json!({
            "name": name,
            "type": 0, // Text channel type
            "parent_id": category_id,
        });

        if let Some(t) = topic {
            payload["topic"] = json!(t);
        }

        if let Some(pos) = position {
            payload["position"] = json!(pos);
        }

        let response = self.http.post(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to create text channel: {} - {}",
                status, body
            )));
        }

        let channel: serde_json::Value = response.json().await?;
        let id = channel["id"]
            .as_str()
            .ok_or_else(|| AppError::Discord("missing channel id in response".to_owned()))?
            .to_owned();

        debug!("text channel created");
        Ok(id)
    }

    /// Create a voice channel
    #[instrument(skip_all, name = "discord.create_voice_channel")]
    pub async fn create_voice_channel(
        &self,
        guild_id: &str,
        name: &str,
        category_id: &str,
        position: Option<i32>,
    ) -> AppResult<String> {
        let url = format!("{}/guilds/{}/channels", self.base_url, guild_id);
        debug!("creating voice channel");

        let mut payload = json!({
            "name": name,
            "type": 2, // Voice channel type
            "parent_id": category_id,
        });

        if let Some(pos) = position {
            payload["position"] = json!(pos);
        }

        let response = self.http.post(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to create voice channel: {} - {}",
                status, body
            )));
        }

        let channel: serde_json::Value = response.json().await?;
        let id = channel["id"]
            .as_str()
            .ok_or_else(|| AppError::Discord("missing channel id in response".to_owned()))?
            .to_owned();

        debug!("voice channel created");
        Ok(id)
    }

    /// Rename a channel
    #[instrument(skip_all, name = "discord.rename_channel")]
    pub async fn rename_channel(&self, channel_id: &str, new_name: &str) -> AppResult<()> {
        let url = format!("{}/channels/{}", self.base_url, channel_id);
        debug!("renaming channel");

        let payload = json!({
            "name": new_name,
        });

        let response = self.http.patch(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to rename channel: {} - {}",
                status, body
            )));
        }

        debug!("channel renamed");
        Ok(())
    }

    /// Move a channel to a different category
    #[instrument(skip_all, name = "discord.move_channel")]
    pub async fn move_channel(&self, channel_id: &str, new_category_id: &str) -> AppResult<()> {
        self.set_parent(channel_id, Some(new_category_id)).await
    }

    pub(crate) async fn set_parent(
        &self,
        channel_id: &str,
        new_category_id: Option<&str>,
    ) -> AppResult<()> {
        let url = format!("{}/channels/{}", self.base_url, channel_id);
        debug!("moving channel");

        let payload = json!({
            "parent_id": new_category_id,
        });

        let response = self.http.patch(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to move channel: {} - {}",
                status, body
            )));
        }

        debug!("channel moved");
        Ok(())
    }

    /// Update channel topic
    #[instrument(skip_all, name = "discord.update_topic")]
    pub async fn update_topic(&self, channel_id: &str, new_topic: &str) -> AppResult<()> {
        self.set_topic(channel_id, Some(new_topic)).await
    }

    pub(crate) async fn set_topic(
        &self,
        channel_id: &str,
        new_topic: Option<&str>,
    ) -> AppResult<()> {
        let url = format!("{}/channels/{}", self.base_url, channel_id);
        debug!("updating channel topic");

        let payload = json!({
            "topic": new_topic,
        });

        let response = self.http.patch(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to update topic: {} - {}",
                status, body
            )));
        }

        debug!("topic updated");
        Ok(())
    }

    /// Create a role
    #[instrument(skip_all, name = "discord.create_role")]
    pub async fn create_role(
        &self,
        guild_id: &str,
        name: &str,
        permissions: u64,
        color: u32,
        hoist: bool,
        mentionable: bool,
    ) -> AppResult<String> {
        let url = format!("{}/guilds/{}/roles", self.base_url, guild_id);
        debug!("creating role");

        let payload = json!({
            "name": name,
            "permissions": permissions.to_string(),
            "color": color,
            "hoist": hoist,
            "mentionable": mentionable,
        });

        let response = self.http.post(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to create role: {} - {}",
                status, body
            )));
        }

        let role: serde_json::Value = response.json().await?;
        let id = role["id"]
            .as_str()
            .ok_or_else(|| AppError::Discord("missing role id in response".to_owned()))?
            .to_owned();

        debug!("role created");
        Ok(id)
    }

    /// Delete a channel
    #[instrument(skip_all, name = "discord.delete_channel")]
    pub async fn delete_channel(&self, channel_id: &str) -> AppResult<()> {
        let url = format!("{}/channels/{}", self.base_url, channel_id);
        debug!("deleting channel");

        let response = self.http.delete(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to delete channel: {} - {}",
                status, body
            )));
        }

        debug!("channel deleted");
        Ok(())
    }

    /// Modify a role's permission bits
    #[instrument(skip_all, name = "discord.modify_role_permissions")]
    pub async fn modify_role_permissions(
        &self,
        guild_id: &str,
        role_id: &str,
        permissions: u64,
    ) -> AppResult<()> {
        let url = format!("{}/guilds/{}/roles/{}", self.base_url, guild_id, role_id);
        debug!("modifying role permissions");

        let payload = json!({ "permissions": permissions.to_string() });

        let response = self.http.patch(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to modify role permissions: {} - {}",
                status, body
            )));
        }

        debug!("role permissions modified");
        Ok(())
    }

    /// Delete a role
    #[instrument(skip_all, name = "discord.delete_role")]
    pub async fn delete_role(&self, guild_id: &str, role_id: &str) -> AppResult<()> {
        let url = format!("{}/guilds/{}/roles/{}", self.base_url, guild_id, role_id);
        debug!("deleting role");

        let response = self.http.delete(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to delete role: {} - {}",
                status, body
            )));
        }

        debug!("role deleted");
        Ok(())
    }

    /// Set a permission overwrite on a channel for a role or member
    #[instrument(skip_all, name = "discord.set_channel_permissions")]
    pub async fn set_channel_permissions(
        &self,
        channel_id: &str,
        overwrite_id: &str,
        overwrite_type: u8,
        allow: u64,
        deny: u64,
    ) -> AppResult<()> {
        let url = format!(
            "{}/channels/{}/permissions/{}",
            self.base_url, channel_id, overwrite_id
        );
        debug!("setting channel permission overwrite");

        let payload = json!({
            "allow": allow.to_string(),
            "deny": deny.to_string(),
            "type": overwrite_type,
        });

        let response = self.http.put(&url).json(&payload).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to set channel permissions: {} - {}",
                status, body
            )));
        }

        debug!("channel permission overwrite set");
        Ok(())
    }

    /// Delete a permission overwrite on a channel
    #[instrument(skip_all, name = "discord.delete_channel_permissions")]
    pub async fn delete_channel_permissions(
        &self,
        channel_id: &str,
        overwrite_id: &str,
    ) -> AppResult<()> {
        let url = format!(
            "{}/channels/{}/permissions/{}",
            self.base_url, channel_id, overwrite_id
        );
        debug!("deleting channel permission overwrite");

        let response = self.http.delete(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to delete channel permissions: {} - {}",
                status, body
            )));
        }

        debug!("channel permission overwrite deleted");
        Ok(())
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
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Discord(format!(
                "failed to create message: {} - {}",
                status, body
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

    /// Delete a message. Returns a typed error so callers can distinguish "we lack permission"
    /// (RedBot's `discord.Forbidden`) and "already gone" (`discord.NotFound`) from real failures,
    /// matching the original on_message fallback behavior.
    #[instrument(skip_all, name = "discord.delete_message")]
    pub async fn delete_message(
        &self,
        channel_id: &str,
        message_id: &str,
    ) -> Result<(), DeleteMessageError> {
        let url = format!(
            "{}/channels/{}/messages/{}",
            self.base_url, channel_id, message_id
        );
        debug!("deleting message");

        let response = self
            .http
            .delete(&url)
            .send()
            .await
            .map_err(|e| DeleteMessageError::Other(AppError::HttpClient(e)))?;

        match response.status() {
            status if status.is_success() => {
                debug!("message deleted");
                Ok(())
            }
            reqwest::StatusCode::FORBIDDEN => Err(DeleteMessageError::Forbidden),
            reqwest::StatusCode::NOT_FOUND => Err(DeleteMessageError::NotFound),
            status => {
                let body = response.text().await.unwrap_or_default();
                Err(DeleteMessageError::Other(AppError::Discord(format!(
                    "failed to delete message: {} - {}",
                    status, body
                ))))
            }
        }
    }
}

/// Outcome of a failed [`DiscordClient::delete_message`] call.
#[derive(Debug)]
pub enum DeleteMessageError {
    /// The bot lacks `MANAGE_MESSAGES` in this channel.
    Forbidden,
    /// The message was already deleted.
    NotFound,
    Other(AppError),
}

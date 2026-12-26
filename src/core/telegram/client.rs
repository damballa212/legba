use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

use crate::core::{
    config::SecretString,
    errors::{AppError, AppResult},
};

use super::models::{
    TelegramApiResponse, TelegramFile, TelegramSendMessageRequest, TelegramUpdate, TelegramUser,
};

#[derive(Deserialize)]
struct WebhookInfo {
    url: String,
}

#[derive(Deserialize)]
struct Administrator {
    user: TelegramUser,
    status: String,
}

const POLLING_CONFLICT: &str = "Telegram polling blocked. Check for another poller or an active webhook. To keep the webhook, set TELEGRAM_WEBHOOK_SECRET. To switch deliberately, run ./quip telegram --delete-webhook. No webhook was changed.";

const TELEGRAM_API_BASE: &str = "https://api.telegram.org";
const TELEGRAM_FILE_BASE: &str = "https://api.telegram.org/file";

#[derive(Clone, Debug)]
pub struct TelegramClient {
    http: Client,
    api_base_url: String,
    file_base_url: String,
    token: SecretString,
}

impl TelegramClient {
    pub fn new(token: String) -> AppResult<Self> {
        if token.trim().is_empty() {
            return Err(AppError::Config(
                "TELEGRAM_BOT_TOKEN cannot be empty".to_owned(),
            ));
        }

        let http = crate::core::transport::client().clone();

        Ok(Self {
            http,
            api_base_url: TELEGRAM_API_BASE.to_owned(),
            file_base_url: TELEGRAM_FILE_BASE.to_owned(),
            token: SecretString::new(token),
        })
    }

    #[cfg(test)]
    pub(crate) fn mock(base_url: String) -> Self {
        let mut client = Self::new("fixture".into()).unwrap();
        client.api_base_url = base_url.clone();
        client.file_base_url = base_url;
        client
    }

    fn method_url(&self, method: &str) -> String {
        format!(
            "{}/bot{}/{}",
            self.api_base_url,
            self.token.expose_secret(),
            method
        )
    }

    fn file_url(&self, file_path: &str) -> String {
        format!(
            "{}/bot{}/{}",
            self.file_base_url,
            self.token.expose_secret(),
            file_path.trim_start_matches('/')
        )
    }

    pub(crate) async fn call<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        body: Value,
    ) -> AppResult<T> {
        let response = self
            .http
            .post(self.method_url(method))
            .json(&body)
            .timeout(Duration::from_secs(if method == "getUpdates" {
                35
            } else {
                15
            }))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        match response.status().as_u16() {
            409 if method == "getUpdates" => return Err(AppError::Config(POLLING_CONFLICT.into())),
            401 | 404 => return Err(AppError::Config("Check TELEGRAM_BOT_TOKEN".into())),
            _ => {}
        }
        parse_telegram_response(crate::core::transport::provider_json(response).await?)
    }

    pub(crate) async fn check_polling(&self) -> AppResult<()> {
        let info: WebhookInfo = self.call("getWebhookInfo", json!({})).await?;
        if !info.url.is_empty() {
            return Err(AppError::Config(POLLING_CONFLICT.into()));
        }
        Ok(())
    }

    pub(crate) async fn updates(&self, offset: i64) -> AppResult<Vec<TelegramUpdate>> {
        let updates: Vec<Value> = self.call("getUpdates", json!({
            "offset":offset, "timeout":25, "limit":10, "allowed_updates":["message","callback_query"]
        })).await?;
        updates
            .into_iter()
            .map(|item| {
                // An unsupported message with a valid update ID must not pin the
                // entire poll batch. Without an ID we cannot safely acknowledge it.
                let update_id = item["update_id"]
                    .as_i64()
                    .filter(|id| *id >= 0)
                    .ok_or_else(|| AppError::Validation("Invalid Telegram update ID".into()))?;
                Ok(serde_json::from_value(item).unwrap_or(TelegramUpdate {
                    update_id,
                    message: None,
                    callback_query: None,
                }))
            })
            .collect()
    }

    pub(crate) async fn is_admin(&self, chat_id: i64, user_id: i64) -> AppResult<bool> {
        let admins: Vec<Administrator> = self
            .call("getChatAdministrators", json!({"chat_id":chat_id}))
            .await?;
        Ok(admins.iter().any(|admin| {
            admin.user.id == user_id
                && !admin.user.is_bot
                && matches!(admin.status.as_str(), "creator" | "administrator")
        }))
    }

    pub(crate) async fn acknowledge(&self, id: &str, notice: Option<&str>) -> AppResult<()> {
        let mut body = json!({"callback_query_id":id});
        if let Some(text) = notice {
            body["text"] = json!(text);
        }
        self.call::<bool>("answerCallbackQuery", body).await?;
        Ok(())
    }

    pub(crate) async fn edit_menu(
        &self,
        chat_id: i64,
        message_id: i64,
        text: &str,
        markup: Value,
    ) -> AppResult<()> {
        self.call::<Value>(
            "editMessageText",
            json!({
                "chat_id":chat_id, "message_id":message_id, "text":text, "reply_markup":markup
            }),
        )
        .await?;
        Ok(())
    }

    /// Fetch the bot's own user info (id, username). Used to detect when a
    /// group message is addressed to the bot via `@username` mention — the
    /// Telegram equivalent of Discord's `@bot` mention trigger.
    pub async fn get_me(&self) -> AppResult<TelegramUser> {
        self.call("getMe", json!({})).await
    }

    pub async fn get_file(&self, file_id: &str) -> AppResult<TelegramFile> {
        self.call("getFile", json!({"file_id":file_id})).await
    }

    pub async fn download_file(&self, file_path: &str) -> AppResult<Vec<u8>> {
        let response = self
            .http
            .get(self.file_url(file_path))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        crate::core::audio::read_bounded(response, crate::core::audio::MAX_BYTES).await
    }

    pub async fn download_file_by_id(&self, file_id: &str) -> AppResult<Vec<u8>> {
        let file = self.get_file(file_id).await?;
        let file_path = file.file_path.ok_or_else(|| {
            AppError::Discord("Telegram getFile response did not include file_path".to_owned())
        })?;
        self.download_file(&file_path).await
    }

    pub async fn send_message(&self, mut payload: TelegramSendMessageRequest) -> AppResult<()> {
        const MAX_UNITS: usize = 4096;
        let text = std::mem::take(&mut payload.text);
        let mut units = 0;
        for ch in text.chars() {
            if units + ch.len_utf16() > MAX_UNITS {
                self.send_part(&payload).await?;
                payload.text.clear();
                units = 0;
            }
            payload.text.push(ch);
            units += ch.len_utf16();
        }
        self.send_part(&payload).await
    }

    async fn send_part(&self, payload: &TelegramSendMessageRequest) -> AppResult<()> {
        self.call::<Value>("sendMessage", serde_json::to_value(payload)?)
            .await?;
        Ok(())
    }

    pub async fn send_voice_reply(
        &self,
        chat_id: i64,
        message_id: i64,
        message_thread_id: Option<i64>,
        ogg: Vec<u8>,
        duration_secs: i64,
    ) -> AppResult<()> {
        let part = reqwest::multipart::Part::bytes(ogg)
            .file_name("translation.ogg")
            .mime_str("audio/ogg")
            .map_err(|e| AppError::Discord(format!("MIME error: {e}")))?;

        let mut form = reqwest::multipart::Form::new()
            .text("chat_id", chat_id.to_string())
            .text("duration", duration_secs.to_string())
            .text("disable_notification", "true")
            .text(
                "reply_parameters",
                json!({ "message_id": message_id }).to_string(),
            )
            .part("voice", part);
        if let Some(id) = message_thread_id {
            form = form.text("message_thread_id", id.to_string());
        }

        let response = self
            .http
            .post(self.method_url("sendVoice"))
            .multipart(form)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;

        parse_telegram_response::<Value>(crate::core::transport::provider_json(response).await?)?;
        Ok(())
    }
}

fn parse_telegram_response<T>(response: TelegramApiResponse<T>) -> AppResult<T> {
    if response.ok {
        response
            .result
            .ok_or_else(|| AppError::Discord("Telegram API returned ok without result".to_owned()))
    } else {
        Err(AppError::Discord("Telegram API request failed".into()))
    }
}

use reqwest::Client;
use serde_json::json;

use crate::core::{
    config::SecretString,
    errors::{AppError, AppResult},
};

use super::models::{TelegramApiResponse, TelegramFile, TelegramSendMessageRequest, TelegramUser};

const TELEGRAM_API_BASE: &str = "https://api.telegram.org";
const TELEGRAM_FILE_BASE: &str = "https://api.telegram.org/file";

fn redact_token_from_error(error: &reqwest::Error) -> String {
    let msg = error.to_string();
    if let Some(start) = msg.find("/bot")
        && let Some(end) = msg[start + 4..].find('/')
    {
        let token = &msg[start + 4..start + 4 + end];
        return msg.replace(token, "REDACTED");
    }
    msg
}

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

    /// Fetch the bot's own user info (id, username). Used to detect when a
    /// group message is addressed to the bot via `@username` mention — the
    /// Telegram equivalent of Discord's `@bot` mention trigger.
    pub async fn get_me(&self) -> AppResult<TelegramUser> {
        let response = self
            .http
            .post(self.method_url("getMe"))
            .send()
            .await
            .map_err(|e| AppError::Discord(redact_token_from_error(&e)))?;

        parse_telegram_response(response.json::<TelegramApiResponse<TelegramUser>>().await?)
    }

    pub async fn get_file(&self, file_id: &str) -> AppResult<TelegramFile> {
        let response = self
            .http
            .post(self.method_url("getFile"))
            .json(&json!({ "file_id": file_id }))
            .send()
            .await
            .map_err(|e| AppError::Discord(redact_token_from_error(&e)))?;

        parse_telegram_response(response.json::<TelegramApiResponse<TelegramFile>>().await?)
    }

    pub async fn download_file(&self, file_path: &str) -> AppResult<Vec<u8>> {
        let response = self
            .http
            .get(self.file_url(file_path))
            .send()
            .await
            .map_err(|e| AppError::Discord(redact_token_from_error(&e)))?;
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
        let response = self
            .http
            .post(self.method_url("sendMessage"))
            .json(payload)
            .send()
            .await
            .map_err(|e| AppError::Discord(redact_token_from_error(&e)))?;

        if !response.status().is_success() {
            return Err(AppError::Discord(format!(
                "Telegram HTTP {}",
                response.status()
            )));
        }
        parse_telegram_response::<serde_json::Value>(
            response
                .json::<TelegramApiResponse<serde_json::Value>>()
                .await?,
        )?;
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
            .map_err(|e| AppError::Discord(redact_token_from_error(&e)))?;

        if !response.status().is_success() {
            return Err(AppError::Discord(format!(
                "Telegram HTTP {}",
                response.status()
            )));
        }
        parse_telegram_response::<serde_json::Value>(
            response
                .json::<TelegramApiResponse<serde_json::Value>>()
                .await?,
        )?;
        Ok(())
    }
}

fn parse_telegram_response<T>(response: TelegramApiResponse<T>) -> AppResult<T> {
    if response.ok {
        response
            .result
            .ok_or_else(|| AppError::Discord("Telegram API returned ok without result".to_owned()))
    } else {
        Err(AppError::Discord(format!(
            "Telegram API error: {}",
            response
                .description
                .unwrap_or_else(|| "unknown error".to_owned())
        )))
    }
}

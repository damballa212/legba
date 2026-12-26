use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUpdate {
    pub update_id: i64,
    pub message: Option<TelegramMessage>,
    pub callback_query: Option<TelegramCallback>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramCallback {
    pub id: String,
    pub from: TelegramUser,
    pub data: Option<String>,
    pub message: Option<TelegramMessage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramMessage {
    pub message_id: i64,
    pub from: Option<TelegramUser>,
    pub sender_chat: Option<TelegramChat>,
    pub reply_markup: Option<TelegramKeyboard>,
    pub chat: TelegramChat,
    pub date: Option<i64>,
    pub text: Option<String>,
    pub caption: Option<String>,
    pub message_thread_id: Option<i64>,
    pub is_topic_message: Option<bool>,
    pub voice: Option<TelegramVoice>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramKeyboard {
    pub inline_keyboard: Vec<Vec<TelegramButton>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramButton {
    pub callback_data: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUser {
    pub id: i64,
    pub is_bot: bool,
    pub first_name: String,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramChat {
    pub id: i64,
    #[serde(rename = "type")]
    pub chat_type: String,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TelegramVoice {
    pub file_id: String,
    pub file_unique_id: Option<String>,
    pub duration: Option<i64>,
    pub mime_type: Option<String>,
    pub file_size: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboundTelegramContent {
    Text(String),
    Setup {
        code: Option<String>,
    },
    Callback {
        id: String,
        action: String,
    },
    Voice {
        caption: Option<String>,
        file_id: String,
        mime_type: Option<String>,
    },
    /// Text that `@mentions` the bot's own username — the Telegram equivalent
    /// of Discord's `@bot <question>` trigger. Carries the question with the
    /// mention stripped out.
    Mention(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundTelegramMessage {
    pub chat_id: i64,
    pub message_id: i64,
    pub message_thread_id: Option<i64>,
    pub message_date: Option<i64>,
    pub user_id: i64,
    pub display_name: String,
    pub content: InboundTelegramContent,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramApiResponse<T> {
    pub ok: bool,
    pub result: Option<T>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramFile {
    pub file_id: String,
    pub file_unique_id: Option<String>,
    pub file_size: Option<i64>,
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TelegramReplyParameters {
    pub message_id: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TelegramSendMessageRequest {
    pub chat_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_thread_id: Option<i64>,
    pub text: String,
    pub disable_notification: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_markup: Option<serde_json::Value>,
    pub reply_parameters: TelegramReplyParameters,
}

impl TelegramSendMessageRequest {
    pub fn translation_reply(chat_id: i64, message_id: i64, text: impl Into<String>) -> Self {
        Self {
            chat_id,
            message_thread_id: None,
            text: text.into(),
            disable_notification: true,
            reply_markup: None,
            reply_parameters: TelegramReplyParameters { message_id },
        }
    }
}

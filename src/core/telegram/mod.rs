pub mod chat_config;
pub mod client;
pub mod models;

use crate::core::errors::{AppError, AppResult};

pub use models::{
    InboundTelegramContent, InboundTelegramMessage, TelegramSendMessageRequest, TelegramUpdate,
};

pub const TELEGRAM_WEBHOOK_SECRET_HEADER: &str = "x-telegram-bot-api-secret-token";

/// Match standalone Telegram handles, keeping email addresses, URLs and
/// longer usernames out of the assistant and optional web search.
fn strip_mention(text: &str, username: &str) -> Option<String> {
    if username.is_empty() {
        return None;
    }
    let needle = format!("@{}", username.to_ascii_lowercase());
    let lower = text.to_ascii_lowercase();
    let mut result = String::new();
    let mut last_end = 0;
    for (start, _) in lower.match_indices(&needle) {
        let end = start + needle.len();
        let left = text[..start].chars().next_back();
        let right = &text[end..];
        let separate = left.is_none_or(|c| c.is_whitespace() || "([{¿¡".contains(c))
            && right
                .trim_start_matches(['.', ',', '!', '?', ':', ';', ')', ']', '}'])
                .chars()
                .next()
                .is_none_or(char::is_whitespace);
        if separate {
            result.push_str(&text[last_end..start]);
            last_end = end;
        }
    }
    if last_end == 0 {
        return None;
    }
    result.push_str(&text[last_end..]);
    Some(result.trim().to_owned())
}

/// `bot_username` (without the `@`) enables detecting `@botusername <question>`
/// mentions — the Telegram equivalent of Discord's `@bot` trigger. Pass `None`
/// to disable mention detection (e.g. if `getMe` failed at startup).
pub fn extract_inbound_message(
    update: &TelegramUpdate,
    bot_username: Option<&str>,
) -> Option<InboundTelegramMessage> {
    let message = update.message.as_ref()?;
    let user = message.from.as_ref()?;
    if user.is_bot {
        return None;
    }

    let display_name = user
        .username
        .as_ref()
        .filter(|username| !username.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| user.first_name.clone());

    let content = if let Some(text) = message.text.as_ref().map(|text| text.trim()) {
        if text.is_empty() || text.starts_with('/') {
            return None;
        }
        match bot_username.and_then(|username| strip_mention(text, username)) {
            Some(question) => {
                if question.is_empty() {
                    return None;
                }
                InboundTelegramContent::Mention(question)
            }
            _ => InboundTelegramContent::Text(text.to_owned()),
        }
    } else {
        let voice = message.voice.as_ref()?;
        InboundTelegramContent::Voice {
            caption: message.caption.clone().filter(|s| !s.trim().is_empty()),
            file_id: voice.file_id.clone(),
            mime_type: voice.mime_type.clone(),
        }
    };

    Some(InboundTelegramMessage {
        chat_id: message.chat.id,
        message_id: message.message_id,
        message_thread_id: if message.is_topic_message == Some(true) {
            Some(message.message_thread_id.filter(|id| *id > 0)?)
        } else {
            None
        },
        message_date: message.date,
        user_id: user.id,
        display_name,
        content,
    })
}

pub fn format_compact_translation(target_lang: &str, translated: &str) -> String {
    let flag = crate::core::languages::flag(target_lang);
    format!("{flag} {}", translated.trim())
}

pub fn verify_webhook_secret(header_value: Option<&str>, expected_secret: &str) -> AppResult<()> {
    let expected = expected_secret.trim();
    if expected.is_empty() {
        return Err(AppError::Config(
            "TELEGRAM_WEBHOOK_SECRET must not be empty".to_owned(),
        ));
    }

    match header_value {
        Some(actual) => {
            use subtle::ConstantTimeEq;
            let a = actual.as_bytes();
            let b = expected.as_bytes();
            if a.len() == b.len() && bool::from(a.ct_eq(b)) {
                Ok(())
            } else {
                Err(AppError::Unauthorized(
                    "missing or invalid Telegram webhook secret".to_owned(),
                ))
            }
        }
        None => Err(AppError::Unauthorized(
            "missing or invalid Telegram webhook secret".to_owned(),
        )),
    }
}

pub fn is_chat_allowed(chat_id: i64, allowed_chat_ids: &[i64], allow_all: bool) -> bool {
    allow_all || allowed_chat_ids.contains(&chat_id)
}

pub fn telegram_context_id(chat_id: i64) -> String {
    format!("telegram:{chat_id}")
}

impl InboundTelegramMessage {
    pub fn context_id(&self) -> String {
        let chat = telegram_context_id(self.chat_id);
        match self.message_thread_id {
            Some(id) => format!("{chat}:topic:{id}"),
            None => chat,
        }
    }
}

pub(crate) fn context_belongs_to_chat(channel: &str, chat_id: i64) -> bool {
    let chat = telegram_context_id(chat_id);
    channel == chat
        || channel
            .strip_prefix(&chat)
            .and_then(|suffix| suffix.strip_prefix(":topic:"))
            .is_some_and(|topic| {
                topic
                    .parse::<i64>()
                    .is_ok_and(|id| id > 0 && id.to_string() == topic)
            })
}

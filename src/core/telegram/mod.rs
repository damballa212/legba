pub mod chat_config;
pub mod client;
pub mod models;

use crate::core::errors::{AppError, AppResult};

pub use models::{
    InboundTelegramContent, InboundTelegramMessage, TelegramSendMessageRequest, TelegramUpdate,
};

pub const TELEGRAM_WEBHOOK_SECRET_HEADER: &str = "x-telegram-bot-api-secret-token";

/// Case-insensitive check for a literal `@username` substring in `text`.
/// Mirrors the Discord gateway's literal-substring mention detection
/// (`core/discord.rs`-adjacent `message_handler.rs`) rather than parsing
/// Telegram's `entities` field, for the same reason: simple and predictable.
fn contains_mention(text: &str, username: &str) -> bool {
    text.to_lowercase()
        .contains(&format!("@{}", username.to_lowercase()))
}

/// Remove every case-insensitive occurrence of `@username` from `text`.
fn strip_mention(text: &str, username: &str) -> String {
    let needle = format!("@{}", username.to_lowercase());
    let haystack_lower = text.to_lowercase();
    let mut result = String::with_capacity(text.len());
    let mut last_end = 0;
    let mut search_start = 0;
    while let Some(pos) = haystack_lower[search_start..].find(&needle) {
        let abs_pos = search_start + pos;
        result.push_str(&text[last_end..abs_pos]);
        last_end = abs_pos + needle.len();
        search_start = last_end;
    }
    result.push_str(&text[last_end..]);
    result.trim().to_owned()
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
        match bot_username {
            Some(username) if contains_mention(text, username) => {
                let question = strip_mention(text, username);
                if question.is_empty() {
                    return None;
                }
                InboundTelegramContent::Mention(question)
            }
            _ => InboundTelegramContent::Text(text.to_owned()),
        }
    } else if let Some(voice) = message.voice.as_ref() {
        InboundTelegramContent::Voice {
            file_id: voice.file_id.clone(),
            mime_type: voice.mime_type.clone(),
        }
    } else {
        return None;
    };

    Some(InboundTelegramMessage {
        chat_id: message.chat.id,
        message_id: message.message_id,
        message_date: message.date,
        user_id: user.id,
        display_name,
        content,
    })
}

pub fn format_compact_translation(target_lang: &str, translated: &str) -> String {
    let flag = match target_lang {
        "ru" => "🇷🇺",
        "es" => "🇪🇸",
        "en" => "🇺🇸",
        "ja" => "🇯🇵",
        _ => "🌐",
    };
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

pub fn parse_allowed_chat_ids(raw: &str) -> AppResult<Vec<i64>> {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse::<i64>().map_err(|_| {
                AppError::Config(format!(
                    "TELEGRAM_ALLOWED_CHAT_IDS contains invalid chat id: {part}"
                ))
            })
        })
        .collect()
}

pub fn is_chat_allowed(chat_id: i64, allowed_chat_ids: &[i64], allow_all: bool) -> bool {
    allow_all || allowed_chat_ids.contains(&chat_id)
}

pub fn telegram_context_id(chat_id: i64) -> String {
    format!("telegram:{chat_id}")
}

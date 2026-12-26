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
    if update.callback_query.is_some() && update.message.is_some() {
        return None;
    }
    let callback = update.callback_query.as_ref();
    let (message, user) = match callback {
        Some(query) => (query.message.as_ref()?, &query.from),
        None => {
            let message = update.message.as_ref()?;
            if message.sender_chat.is_some() {
                // Anonymous admins and channel posts have no verifiable human actor.
                return None;
            }
            (message, message.from.as_ref()?)
        }
    };
    let valid_chat = match message.chat.chat_type.as_str() {
        "private" => message.chat.id == user.id,
        "group" | "supergroup" => message.chat.id < 0,
        _ => false,
    };
    if !valid_chat || user.id <= 0 || user.is_bot || message.message_id <= 0 {
        return None;
    }
    // Captions never run commands. Never forward slash commands (including
    // invite payloads) as ordinary text or as part of an audio transcript.
    if message
        .caption
        .as_deref()
        .is_some_and(|s| s.trim_start().starts_with('/'))
    {
        return None;
    }

    let display_name = user
        .username
        .as_ref()
        .filter(|username| !username.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| user.first_name.clone());

    let content = if let Some(query) = callback {
        let action = query.data.as_ref()?;
        // A client can submit data that is not on the displayed keyboard.
        if !action.starts_with("q:")
            || action.len() > 64
            || query.id.is_empty()
            || query.id.len() > 100
            || message.date == Some(0)
            || !message.from.as_ref().is_some_and(|user| user.is_bot)
            || !message.reply_markup.as_ref().is_some_and(|keyboard| {
                keyboard
                    .inline_keyboard
                    .iter()
                    .flatten()
                    .any(|button| button.callback_data.as_ref() == Some(action))
            })
        {
            return None;
        }
        InboundTelegramContent::Callback {
            id: query.id.clone(),
            action: action.clone(),
        }
    } else if let Some(text) = message.text.as_ref().map(|text| text.trim()) {
        if text.starts_with('/') {
            setup_command(text, bot_username)?
        } else if text.is_empty() {
            return None;
        } else {
            match bot_username.and_then(|username| strip_mention(text, username)) {
                Some(question) => {
                    if question.is_empty() {
                        return None;
                    }
                    InboundTelegramContent::Mention(question)
                }
                _ => InboundTelegramContent::Text(text.to_owned()),
            }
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

fn setup_command(text: &str, username: Option<&str>) -> Option<InboundTelegramContent> {
    let mut parts = text.split_whitespace();
    let mut command = parts.next()?.splitn(2, '@');
    let name = command.next()?;
    if let Some(target) = command.next()
        && !target.eq_ignore_ascii_case(username?)
    {
        return None;
    }
    let code = parts.next();
    if !matches!(name, "/start" | "/setup")
        || parts.next().is_some()
        || code.is_some_and(|s| {
            s.len() > 64
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
    {
        return None;
    }
    Some(InboundTelegramContent::Setup {
        code: code.map(str::to_owned),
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

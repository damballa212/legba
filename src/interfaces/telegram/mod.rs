mod commands;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

const TELEGRAM_DB_CONTEXT_TIMEOUT: Duration = Duration::from_millis(750);
const COMMAND_PREFIX: &str = "!aiadmin";

use crate::{
    app::AppState,
    core::{
        chat::{ChatResponse, answer_bilingual, answer_term, lang_flag, question_term},
        errors::AppError,
        telegram::{
            InboundTelegramContent, TELEGRAM_WEBHOOK_SECRET_HEADER, TelegramSendMessageRequest,
            TelegramUpdate, chat_config, client::TelegramClient, extract_inbound_message,
            format_compact_translation, is_chat_allowed, telegram_context_id,
            verify_webhook_secret,
        },
        translation::{
            TranslationPlatform, TranslationSourceType,
            service::{self, TranslationResult},
        },
    },
    interfaces::http::{
        ai::AppErrorResponse,
        transcribe::{call_whisper, text_to_ogg_voice},
    },
};

/// Resolve a chat's configured language pair, falling back to the original
/// es/ru default when the chat has no `telegram_chat_config` row (or the DB
/// is unavailable) — preserves pre-existing chats' behavior unchanged.
async fn resolve_langs(state: &AppState, chat_id: i64) -> (String, String) {
    let Some(pool) = state.db.as_ref() else {
        return (
            commands::DEFAULT_LANG_A.to_owned(),
            commands::DEFAULT_LANG_B.to_owned(),
        );
    };
    match chat_config::get(pool, chat_id).await {
        Ok(Some(cfg)) => (cfg.lang_a, cfg.lang_b),
        _ => (
            commands::DEFAULT_LANG_A.to_owned(),
            commands::DEFAULT_LANG_B.to_owned(),
        ),
    }
}

pub async fn telegram_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(update): Json<TelegramUpdate>,
) -> Result<(StatusCode, Json<Value>), AppErrorResponse> {
    let expected_secret = state
        .config
        .telegram_webhook_secret
        .as_ref()
        .ok_or_else(|| {
            AppErrorResponse(AppError::Config(
                "TELEGRAM_WEBHOOK_SECRET is required for Telegram webhook".to_owned(),
            ))
        })?
        .expose_secret()
        .to_owned();

    let header_value = headers
        .get(TELEGRAM_WEBHOOK_SECRET_HEADER)
        .and_then(|value| value.to_str().ok());
    verify_webhook_secret(header_value, &expected_secret).map_err(AppErrorResponse)?;

    let Some(inbound) = extract_inbound_message(&update, state.telegram_bot_username.as_deref())
    else {
        return Ok((StatusCode::OK, Json(json!({ "ok": true, "ignored": true }))));
    };

    if !is_chat_allowed(
        inbound.chat_id,
        &state.config.telegram_allowed_chat_ids,
        state.config.telegram_allow_all_chats,
    ) {
        return Err(AppErrorResponse(AppError::Unauthorized(format!(
            "Telegram chat {} is not allowed",
            inbound.chat_id
        ))));
    }

    if state.config.telegram_bot_token.is_none() {
        return Err(AppErrorResponse(AppError::Config(
            "TELEGRAM_BOT_TOKEN is required".to_owned(),
        )));
    }

    tokio::spawn(async move {
        if let Err(error) = process_inbound_message(state, inbound).await {
            warn!(error = %error, "Telegram message processing failed");
        }
    });

    Ok((StatusCode::OK, Json(json!({ "ok": true }))))
}

async fn process_inbound_message(
    state: AppState,
    inbound: crate::core::telegram::models::InboundTelegramMessage,
) -> Result<(), AppError> {
    let started_at = Instant::now();
    info!(
        chat_id = inbound.chat_id,
        message_id = inbound.message_id,
        update_age_secs = telegram_update_age_secs(inbound.message_date),
        "Telegram update received"
    );

    let token = state
        .config
        .telegram_bot_token
        .as_ref()
        .ok_or_else(|| AppError::Config("TELEGRAM_BOT_TOKEN is required".to_owned()))?
        .expose_secret()
        .to_owned();
    let telegram = TelegramClient::new(token)?;
    let context_id = telegram_context_id(inbound.chat_id);

    if let InboundTelegramContent::Text(text) = &inbound.content
        && let Some(rest) = text.trim().strip_prefix(COMMAND_PREFIX)
    {
        let reply = match state.db.as_ref() {
            Some(pool) => commands::dispatch(pool, inbound.chat_id, rest.trim()).await,
            None => "❌ Base de datos no configurada.".to_owned(),
        };
        telegram
            .send_message(TelegramSendMessageRequest::translation_reply(
                inbound.chat_id,
                inbound.message_id,
                reply,
            ))
            .await?;
        return Ok(());
    }

    let (lang_a, lang_b) = resolve_langs(&state, inbound.chat_id).await;

    match inbound.content {
        InboundTelegramContent::Text(text) => {
            let result = translate_text_for_telegram(
                &state,
                &context_id,
                &text,
                inbound.user_id,
                &inbound.display_name,
                &lang_a,
                &lang_b,
            )
            .await?;
            telegram
                .send_message(TelegramSendMessageRequest::translation_reply(
                    inbound.chat_id,
                    inbound.message_id,
                    format_compact_translation(&result.target_lang, &result.translated),
                ))
                .await?;
            info!(
                chat_id = inbound.chat_id,
                message_id = inbound.message_id,
                total_ms = started_at.elapsed().as_millis(),
                "Telegram text message processed"
            );
        }
        InboundTelegramContent::Voice { file_id, mime_type } => {
            let voice_started_at = Instant::now();
            let audio = telegram.download_file_by_id(&file_id).await?;
            info!(
                chat_id = inbound.chat_id,
                message_id = inbound.message_id,
                download_ms = voice_started_at.elapsed().as_millis(),
                bytes = audio.len(),
                "Telegram voice downloaded"
            );
            let transcript = transcribe_telegram_audio(&state, &audio, mime_type).await?;
            let result = translate_text_for_telegram(
                &state,
                &context_id,
                &transcript,
                inbound.user_id,
                &inbound.display_name,
                &lang_a,
                &lang_b,
            )
            .await?;
            let text_reply = format!(
                "🎙️ {}\n{}",
                transcript,
                format_compact_translation(&result.target_lang, &result.translated)
            );
            telegram
                .send_message(TelegramSendMessageRequest::translation_reply(
                    inbound.chat_id,
                    inbound.message_id,
                    text_reply,
                ))
                .await?;

            if let Ok((ogg, _waveform, duration)) = translated_voice(&state, &result).await {
                let duration_secs = duration.ceil().max(1.0) as i64;
                telegram
                    .send_voice_reply(inbound.chat_id, inbound.message_id, ogg, duration_secs)
                    .await?;
            }
            info!(
                chat_id = inbound.chat_id,
                message_id = inbound.message_id,
                total_ms = started_at.elapsed().as_millis(),
                "Telegram voice message processed"
            );
        }
        InboundTelegramContent::Mention(question) => {
            let response = answer_bilingual(&state.config, &question, &lang_a, &lang_b).await?;
            let text_reply =
                mention_reply_text(&lang_a, &lang_b, &response, &inbound.display_name);
            telegram
                .send_message(TelegramSendMessageRequest::translation_reply(
                    inbound.chat_id,
                    inbound.message_id,
                    text_reply,
                ))
                .await?;
            info!(
                chat_id = inbound.chat_id,
                message_id = inbound.message_id,
                total_ms = started_at.elapsed().as_millis(),
                "Telegram mention chat processed"
            );
        }
    }

    Ok(())
}

async fn translate_text_for_telegram(
    state: &AppState,
    context_id: &str,
    text: &str,
    user_id: i64,
    display_name: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<TranslationResult, AppError> {
    let req = service::TranslationRequest {
        text: text.to_owned(),
        lang_a: lang_a.to_owned(),
        lang_b: lang_b.to_owned(),
        extra_langs: vec![],
        channel_id: context_id.to_owned(),
        user_id: Some(user_id.to_string()),
        display_name: Some(display_name.to_owned()),
        message_id: None,
        platform: TranslationPlatform::Telegram,
        source_type: TranslationSourceType::Text,
        db_context_timeout: Some(TELEGRAM_DB_CONTEXT_TIMEOUT),
    };

    service::translate(&state.config, state.db.as_ref(), &req).await
}

/// Plain-text equivalent of RedBot's two-field mention embed: a labeled
/// bilingual question block, a labeled bilingual answer block, and a footer
/// crediting who asked — Telegram has no embeds, so this flattens to text.
fn mention_reply_text(
    lang_a: &str,
    lang_b: &str,
    response: &ChatResponse,
    display_name: &str,
) -> String {
    let flag_a = lang_flag(lang_a);
    let flag_b = lang_flag(lang_b);
    format!(
        "❓ {} · {}\n{flag_a} {}\n{flag_b} {}\n\n💬 {} · {}\n{flag_a} {}\n{flag_b} {}\n\n🤖 IA · {display_name}",
        question_term(lang_a),
        question_term(lang_b),
        response.question_a,
        response.question_b,
        answer_term(lang_a),
        answer_term(lang_b),
        response.answer_a,
        response.answer_b,
    )
}

fn telegram_update_age_secs(message_date: Option<i64>) -> Option<u64> {
    let message_date = message_date?;
    if message_date < 0 {
        return None;
    }

    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(now.saturating_sub(message_date as u64))
}

async fn transcribe_telegram_audio(
    state: &AppState,
    audio: &[u8],
    mime_type: Option<String>,
) -> Result<String, AppError> {
    let api_key = state
        .config
        .translation_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured for transcription".to_owned()))?
        .expose_secret()
        .to_owned();

    call_whisper(
        &api_key,
        &state.config.translation_base_url,
        audio,
        mime_type.as_deref().unwrap_or("audio/ogg"),
        None,
    )
    .await
}

async fn translated_voice(
    state: &AppState,
    result: &TranslationResult,
) -> Result<(Vec<u8>, Vec<u8>, f32), AppError> {
    let api_key = state
        .config
        .translation_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured for TTS".to_owned()))?
        .expose_secret()
        .to_owned();

    text_to_ogg_voice(
        &api_key,
        &state.config.translation_base_url,
        &result.translated,
        &result.target_lang,
    )
    .await
}

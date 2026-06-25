use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::time::timeout;
use tracing::{info, warn};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        telegram::{
            InboundTelegramContent, TELEGRAM_WEBHOOK_SECRET_HEADER, TelegramSendMessageRequest,
            TelegramUpdate, client::TelegramClient, extract_inbound_message,
            format_compact_translation, is_chat_allowed, telegram_context_id,
            verify_webhook_secret,
        },
        translation::{
            HistoryEntry, Speaker, get_history, get_speakers, prompt::build_messages, push_history,
            update_speaker,
        },
    },
    interfaces::http::{
        ai::AppErrorResponse,
        transcribe::{call_whisper, text_to_ogg_voice},
        translate::{ModelSlot, call_translation_with_fallback},
    },
};

const LANG_A: &str = "es";
const LANG_B: &str = "ru";
const TELEGRAM_DB_CONTEXT_TIMEOUT: Duration = Duration::from_millis(750);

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

    let Some(inbound) = extract_inbound_message(&update) else {
        return Ok((StatusCode::OK, Json(json!({ "ok": true, "ignored": true }))));
    };

    if !is_chat_allowed(inbound.chat_id, &state.config.telegram_allowed_chat_ids) {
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

    match inbound.content {
        InboundTelegramContent::Text(text) => {
            let translated = translate_text_for_telegram(
                &state,
                &context_id,
                &text,
                inbound.user_id,
                &inbound.display_name,
            )
            .await?;
            telegram
                .send_message(TelegramSendMessageRequest::translation_reply(
                    inbound.chat_id,
                    inbound.message_id,
                    format_compact_translation(&translated.target_lang, &translated.translated),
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
            let translated = translate_text_for_telegram(
                &state,
                &context_id,
                &transcript,
                inbound.user_id,
                &inbound.display_name,
            )
            .await?;
            let text_reply = format!(
                "🎙️ {}\n{}",
                transcript,
                format_compact_translation(&translated.target_lang, &translated.translated)
            );
            telegram
                .send_message(TelegramSendMessageRequest::translation_reply(
                    inbound.chat_id,
                    inbound.message_id,
                    text_reply,
                ))
                .await?;

            if let Ok((ogg, _waveform, duration)) = translated_voice(&state, &translated).await {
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
    }

    Ok(())
}

struct TelegramTranslation {
    translated: String,
    target_lang: String,
}

async fn translate_text_for_telegram(
    state: &AppState,
    context_id: &str,
    text: &str,
    user_id: i64,
    display_name: &str,
) -> Result<TelegramTranslation, AppError> {
    if !state.config.ai_enabled {
        return Err(AppError::Config(
            "AI features are not enabled. Set AI_ENABLED=true".to_owned(),
        ));
    }

    let api_key = state
        .config
        .translation_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured for translation".to_owned()))?
        .expose_secret()
        .to_owned();

    let fallback_api_key = state
        .config
        .translation_fallback_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());
    let fallback2_api_key = state
        .config
        .translation_fallback2_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());

    let db_started_at = Instant::now();
    let (history, speakers) = load_translation_context(state, context_id).await;
    info!(
        context_id = %context_id,
        db_context_ms = db_started_at.elapsed().as_millis(),
        history_count = history.len(),
        speaker_count = speakers.len(),
        "Telegram translation context loaded"
    );

    let messages = build_messages(
        text,
        LANG_A,
        LANG_B,
        &[],
        &history,
        &speakers,
        Some(&user_id.to_string()),
        Some(display_name),
    );
    let fallback2 = state
        .config
        .translation_fallback2_model
        .as_deref()
        .map(|m| ModelSlot {
            model: m,
            base_url: &state.config.translation_fallback2_base_url,
            api_key: &fallback2_api_key,
        });

    let (translation, _model_used) = call_translation_with_fallback(
        &state.config.translation_model,
        state.config.translation_fallback_model.as_deref(),
        &state.config.translation_base_url,
        &api_key,
        &state.config.translation_fallback_base_url,
        &fallback_api_key,
        fallback2.as_ref(),
        &messages,
        text,
        LANG_A,
        LANG_B,
    )
    .await?;

    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let context_id = context_id.to_owned();
        let text = text.to_owned();
        let translated_for_history = translation.translated.clone();
        let source_lang = translation.source_lang.clone();
        let user_id = user_id.to_string();
        let display_name = display_name.to_owned();

        tokio::spawn(async move {
            let history_started_at = Instant::now();
            if let Err(error) =
                push_history(&pool, &context_id, &text, &translated_for_history).await
            {
                warn!(error = %error, context_id = %context_id, "failed to save Telegram translation history");
                return;
            }
            if let Err(error) =
                update_speaker(&pool, &context_id, &user_id, &display_name, &source_lang).await
            {
                warn!(error = %error, context_id = %context_id, "failed to update Telegram speaker");
                return;
            }
            info!(
                context_id = %context_id,
                db_history_ms = history_started_at.elapsed().as_millis(),
                "Telegram translation history saved"
            );
        });
    }

    Ok(TelegramTranslation {
        translated: translation.translated,
        target_lang: translation.target_lang,
    })
}

async fn load_translation_context(
    state: &AppState,
    context_id: &str,
) -> (Vec<HistoryEntry>, Vec<Speaker>) {
    let Some(pool) = state.db.as_ref() else {
        return (vec![], vec![]);
    };

    match timeout(TELEGRAM_DB_CONTEXT_TIMEOUT, async {
        let history = get_history(pool, context_id).await.unwrap_or_else(|error| {
            warn!(error = %error, context_id = %context_id, "failed to load Telegram translation history");
            vec![]
        });
        let speakers = get_speakers(pool, context_id).await.unwrap_or_else(|error| {
            warn!(error = %error, context_id = %context_id, "failed to load Telegram speakers");
            vec![]
        });
        (history, speakers)
    })
    .await
    {
        Ok(context) => context,
        Err(_) => {
            warn!(
                context_id = %context_id,
                timeout_ms = TELEGRAM_DB_CONTEXT_TIMEOUT.as_millis(),
                "timed out loading Telegram translation context; translating without history"
            );
            (vec![], vec![])
        }
    }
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
    translated: &TelegramTranslation,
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
        &translated.translated,
        &translated.target_lang,
    )
    .await
}

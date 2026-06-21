use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{
            get_history, get_speakers, push_history, update_speaker,
            prompt::build_messages,
        },
    },
    interfaces::http::{ai::AppErrorResponse, transcribe::call_whisper, translate},
};

#[derive(Debug, Deserialize)]
pub struct TranscribeLiveRequest {
    /// Base64-encoded audio (e.g. WAV 16 kHz mono from voice channel).
    pub audio_b64: String,
    pub mime_type: String,
    pub lang_a: String,
    pub lang_b: String,
    pub username: Option<String>,
    pub user_id: Option<String>,
    pub channel_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TranscribeLiveResponse {
    pub transcript: String,
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
}

/// POST /guilds/{guild_id}/transcribe-live
///
/// Transcribes and translates a pre-encoded audio chunk from a live voice
/// channel. The caller (Python cog) handles silence detection, chunking,
/// and posting the result as a text embed. No TTS here.
#[instrument(skip(state, body), name = "http.transcribe_live")]
pub async fn transcribe_live(
    State(state): State<AppState>,
    Path(_guild_id): Path<String>,
    Json(body): Json<TranscribeLiveRequest>,
) -> Result<(StatusCode, Json<TranscribeLiveResponse>), AppErrorResponse> {
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features not enabled".to_owned(),
        )));
    }

    if body.audio_b64.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "audio_b64 is empty".to_owned(),
        )));
    }

    let api_key = state
        .config
        .translation_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured for transcription".to_owned()))?
        .expose_secret()
        .to_owned();

    let lang_a = body.lang_a.to_lowercase();
    let lang_b = body.lang_b.to_lowercase();
    let channel_id = body
        .channel_id
        .clone()
        .unwrap_or_else(|| "unknown".to_owned());

    info!(mime = %body.mime_type, user = ?body.username, "live transcription chunk");

    // 1. Decode audio
    let audio_bytes = BASE64
        .decode(&body.audio_b64)
        .map_err(|e| AppError::Validation(format!("Invalid base64 audio: {e}")))?;

    // 2. Look up speaker info for language hint
    let extra_langs: Vec<String> = Vec::new();

    let (history, speakers) = if let Some(pool) = state.db.as_ref() {
        let h = get_history(pool, &channel_id).await.unwrap_or_default();
        let s = get_speakers(pool, &channel_id).await.unwrap_or_default();
        (h, s)
    } else {
        (vec![], vec![])
    };

    let lang_hint = body
        .user_id
        .as_deref()
        .and_then(|uid| speakers.iter().find(|s| s.user_id == uid))
        .map(|s| s.lang.as_str());

    // 3. Transcribe with Whisper
    let transcript = call_whisper(
        &api_key,
        &state.config.translation_base_url,
        &audio_bytes,
        &body.mime_type,
        lang_hint,
    )
    .await
    .map_err(AppErrorResponse)?;

    if transcript.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "Empty transcription result".to_owned(),
        )));
    }

    info!(transcript = %transcript, lang_hint = ?lang_hint, "live whisper transcription done");

    // 4. Translate using existing pipeline

    let messages = build_messages(
        &transcript,
        &lang_a,
        &lang_b,
        &extra_langs,
        &history,
        &speakers,
        body.user_id.as_deref(),
        body.username.as_deref(),
    );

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

    let fallback2 = state.config.translation_fallback2_model.as_deref().map(|m| {
        translate::ModelSlot {
            model: m,
            base_url: &state.config.translation_fallback2_base_url,
            api_key: &fallback2_api_key,
        }
    });

    let (translated_raw, _model_used) = translate::call_with_fallback(
        &state.config.translation_model,
        state.config.translation_fallback_model.as_deref(),
        &state.config.translation_base_url,
        &api_key,
        &state.config.translation_fallback_base_url,
        &fallback_api_key,
        fallback2.as_ref(),
        &messages,
    )
    .await
    .map_err(AppErrorResponse)?;

    let (translated, source_lang, target_lang) =
        translate::parse_translation_response(&translated_raw, &transcript, &lang_a, &lang_b);

    info!(source = %source_lang, target = %target_lang, "live translation done");

    // 4. Persist asynchronously
    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let transcript_clone = transcript.clone();
        let translated_clone = translated.clone();
        let source_lang_clone = source_lang.clone();
        let sender_user_id = body.user_id.clone();
        let sender_display_name = body.username.clone().unwrap_or_default();

        tokio::spawn(async move {
            if let Err(e) =
                push_history(&pool, &channel_id, &transcript_clone, &translated_clone).await
            {
                warn!(error = %e, "failed to save live history");
            }
            if let Some(uid) = sender_user_id {
                if let Err(e) = update_speaker(
                    &pool,
                    &channel_id,
                    &uid,
                    &sender_display_name,
                    &source_lang_clone,
                )
                .await
                {
                    warn!(error = %e, "failed to update live speaker");
                }
            }
        });
    }

    Ok((
        StatusCode::OK,
        Json(TranscribeLiveResponse {
            transcript,
            translated,
            source_lang,
            target_lang,
        }),
    ))
}

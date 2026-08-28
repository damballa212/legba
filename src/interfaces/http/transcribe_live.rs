use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{
            TranslationPlatform, TranslationSourceType,
            service::{self, validate_langs},
        },
    },
    interfaces::http::{ai::AppErrorResponse, transcribe::call_whisper},
};

#[derive(Debug, Deserialize)]
pub struct TranscribeLiveRequest {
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

    let (api_key, base_url, model) = state
        .config
        .whisper_credentials()
        .ok_or_else(|| AppError::Config("No API key configured for transcription".to_owned()))?;
    let api_key = api_key.expose_secret().to_owned();
    let base_url = base_url.to_owned();
    let model = model.to_owned();

    let (lang_a, lang_b, extra_langs) =
        validate_langs(&body.lang_a, &body.lang_b, &[]).map_err(AppErrorResponse)?;

    let channel_id = body
        .channel_id
        .clone()
        .unwrap_or_else(|| "unknown".to_owned());

    info!(mime = %body.mime_type, user = ?body.username, "live transcription chunk");

    let audio_bytes = BASE64
        .decode(&body.audio_b64)
        .map_err(|e| AppError::Validation(format!("Invalid base64 audio: {e}")))?;

    let transcript = call_whisper(
        &api_key,
        &base_url,
        &model,
        &audio_bytes,
        &body.mime_type,
        None,
    )
    .await
    .map_err(AppErrorResponse)?;

    if transcript.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "Empty transcription result".to_owned(),
        )));
    }

    info!(transcript = %transcript, "live whisper transcription done");

    let req = service::TranslationRequest {
        text: transcript.clone(),
        lang_a,
        lang_b,
        extra_langs,
        channel_id,
        user_id: body.user_id.clone(),
        display_name: body.username.clone(),
        message_id: None,
        platform: TranslationPlatform::Discord,
        source_type: TranslationSourceType::LiveVoice,
        db_context_timeout: None,
    };

    let result = service::translate(&state.config, state.db.as_ref(), &req)
        .await
        .map_err(AppErrorResponse)?;

    info!(source = %result.source_lang, target = %result.target_lang, "live translation done");

    Ok((
        StatusCode::OK,
        Json(TranscribeLiveResponse {
            transcript,
            translated: result.translated,
            source_lang: result.source_lang,
            target_lang: result.target_lang,
        }),
    ))
}

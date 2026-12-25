use crate::{
    app::AppState,
    core::{
        conversation,
        translation::{TranslationPlatform, TranslationRequest, service::validate_langs},
        voice::{self, AudioInput},
    },
    interfaces::http::AppErrorResponse,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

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
    Path(guild_id): Path<String>,
    Json(body): Json<TranscribeLiveRequest>,
) -> Result<(StatusCode, Json<TranscribeLiveResponse>), AppErrorResponse> {
    let (lang_a, lang_b, extra_langs) = validate_langs(&body.lang_a, &body.lang_b, &[])?;
    let channel_id = conversation::api(&guild_id, body.channel_id.as_deref());
    let (transcript, result) = voice::transcribe_and_translate(
        &state.config,
        state.db.as_ref(),
        AudioInput::LiveBase64(&body.audio_b64),
        &body.mime_type,
        |text, source_type| TranslationRequest {
            text,
            lang_a,
            lang_b,
            extra_langs,
            channel_id,
            user_id: body.user_id,
            display_name: body.username,
            message_id: None,
            platform: TranslationPlatform::Api,
            source_type,
            db_context_timeout: None,
        },
    )
    .await?;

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

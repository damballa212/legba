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
pub struct TranscribeRequest {
    pub audio_url: String,
    pub mime_type: String,
    pub lang_a: String,
    pub lang_b: String,
    pub username: Option<String>,
    pub user_id: Option<String>,
    pub channel_id: Option<String>,
    pub message_id: Option<String>,
    #[serde(default)]
    pub extra_langs: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct TranscribeResponse {
    pub transcript: String,
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
}

/// POST /guilds/{guild_id}/transcribe
#[instrument(skip_all, name = "http.transcribe")]
pub async fn transcribe(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    #[cfg(feature = "discord-admin")] owner: Option<
        axum::Extension<crate::core::auth::discord::VerifiedOwner>,
    >,
    Json(body): Json<TranscribeRequest>,
) -> Result<(StatusCode, Json<TranscribeResponse>), AppErrorResponse> {
    let (lang_a, lang_b, extra_langs) =
        validate_langs(&body.lang_a, &body.lang_b, &body.extra_langs)?;
    let channel_id = conversation::api(&guild_id, body.channel_id.as_deref());
    let (transcript, result) = voice::transcribe_and_translate(
        &state.config,
        state.db.as_ref(),
        AudioInput::DiscordAttachment(&body.audio_url),
        &body.mime_type,
        |text, source_type| TranslationRequest {
            text,
            lang_a,
            lang_b,
            extra_langs,
            channel_id,
            user_id: body.user_id,
            display_name: body.username,
            message_id: body.message_id.clone(),
            platform: TranslationPlatform::Api,
            source_type,
            db_context_timeout: None,
        },
    )
    .await?;

    #[cfg(feature = "discord-admin")]
    if owner.is_some()
        && state.config.discord_admin_enabled
        && state.config.discord_bot_token.is_some()
        && let Some(discord) = state.discord
        && let Some(destination) = body.channel_id.filter(|s| valid_id(s))
        && valid_id(&guild_id)
        && state.config.tts_credentials().is_some()
    {
        let speech = result.clone();
        let work = state.work.clone();
        if !work.submit(
            format!("discord:{guild_id}"),
            conversation::discord(&guild_id, &destination),
            "api".into(),
            crate::core::work::Kind::Voice,
            async move {
                let Ok(channels) = discord.get_channels(&guild_id).await else {
                    return;
                };
                if channels.iter().any(|c| c.id == destination)
                    && voice::post_discord_reply(
                        &state.config,
                        &speech,
                        &destination,
                        body.message_id.as_deref(),
                    )
                    .await
                    .is_err()
                {
                    tracing::warn!("TTS background task failed");
                }
            },
        ) {
            tracing::warn!("Optional speech queue full");
        }
    }

    Ok((
        StatusCode::OK,
        Json(TranscribeResponse {
            transcript,
            translated: result.translated,
            source_lang: result.source_lang,
            target_lang: result.target_lang,
        }),
    ))
}

#[cfg(feature = "discord-admin")]
fn valid_id(id: &str) -> bool {
    id.parse::<u64>()
        .is_ok_and(|n| n != 0 && n.to_string() == id)
}

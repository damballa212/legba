use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use std::time::Instant;
use tracing::{info, instrument, warn};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{
            ModelSlot, call_translation_with_fallback, get_history, get_speakers,
            is_unambiguous_lang, normalize_supported_lang, prompt::build_messages, push_history,
            update_speaker,
        },
    },
    interfaces::http::ai::AppErrorResponse,
};

#[derive(Debug, Deserialize)]
pub struct TranslateRequest {
    pub text: String,
    pub lang_a: String,
    pub lang_b: String,
    pub username: Option<String>,
    pub user_id: Option<String>,
    pub channel_id: Option<String>,
    #[serde(default)]
    pub extra_langs: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct TranslateResponse {
    pub original: String,
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
    pub model_used: String,
}

/// POST /guilds/{guild_id}/translate
#[instrument(skip(state), name = "http.translate")]
pub async fn translate(
    State(state): State<AppState>,
    Path(_guild_id): Path<String>,
    Json(body): Json<TranslateRequest>,
) -> Result<(StatusCode, Json<TranslateResponse>), AppErrorResponse> {
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features are not enabled. Set AI_ENABLED=true in .env".to_owned(),
        )));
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
    let fallback_base_url = state.config.translation_fallback_base_url.clone();

    let fallback2_api_key = state
        .config
        .translation_fallback2_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());
    let fallback2_base_url = state.config.translation_fallback2_base_url.clone();

    let started_at = Instant::now();
    let text = body.text.trim().to_owned();
    if text.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "text must not be empty".to_owned(),
        )));
    }

    let lang_a = normalize_supported_lang(&body.lang_a).ok_or_else(|| {
        AppErrorResponse(AppError::Validation(format!(
            "invalid lang_a '{}': expected a supported ISO 639-1 code",
            body.lang_a
        )))
    })?;
    let lang_b = normalize_supported_lang(&body.lang_b).ok_or_else(|| {
        AppErrorResponse(AppError::Validation(format!(
            "invalid lang_b '{}': expected a supported ISO 639-1 code",
            body.lang_b
        )))
    })?;
    let extra_langs: Vec<String> = body
        .extra_langs
        .iter()
        .filter_map(|l| normalize_supported_lang(l))
        .filter(|l| l != &lang_a && l != &lang_b)
        .collect();
    let channel_id = body.channel_id.as_deref().unwrap_or("unknown");

    let (history, speakers) = if let Some(pool) = state.db.as_ref() {
        let h = get_history(pool, channel_id).await.unwrap_or_default();
        let s = get_speakers(pool, channel_id).await.unwrap_or_default();
        (h, s)
    } else {
        (vec![], vec![])
    };

    let messages = build_messages(
        &text,
        &lang_a,
        &lang_b,
        &extra_langs,
        &history,
        &speakers,
        body.user_id.as_deref(),
        body.username.as_deref(),
    );

    let fallback2 = state
        .config
        .translation_fallback2_model
        .as_deref()
        .map(|m| ModelSlot {
            model: m,
            base_url: &fallback2_base_url,
            api_key: &fallback2_api_key,
        });

    let (translation, model_used) = call_translation_with_fallback(
        &state.config.translation_model,
        state.config.translation_fallback_model.as_deref(),
        &state.config.translation_base_url,
        &api_key,
        &fallback_base_url,
        &fallback_api_key,
        fallback2.as_ref(),
        &messages,
        &text,
        &lang_a,
        &lang_b,
    )
    .await
    .map_err(AppErrorResponse)?;

    if translation.translated.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Translation returned empty response".to_owned(),
        )));
    }

    info!(
        source = %translation.source_lang,
        target = %translation.target_lang,
        model = %model_used,
        latency_ms = started_at.elapsed().as_millis(),
        "translation complete"
    );

    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let channel_id = channel_id.to_owned();
        let text_clone = text.clone();
        let translated_clone = translation.translated.clone();
        let source_lang_clone = translation.source_lang.clone();
        let sender_user_id = body.user_id.clone();
        let sender_display_name = body.username.clone().unwrap_or_default();
        let text_is_unambiguous = is_unambiguous_lang(&text);

        tokio::spawn(async move {
            if let Err(e) = push_history(&pool, &channel_id, &text_clone, &translated_clone).await {
                warn!(error = %e, "failed to save translation history");
            }
            if text_is_unambiguous
                && let Some(uid) = sender_user_id
                && let Err(e) = update_speaker(
                    &pool,
                    &channel_id,
                    &uid,
                    &sender_display_name,
                    &source_lang_clone,
                )
                .await
            {
                warn!(error = %e, "failed to update speaker");
            }
        });
    }

    Ok((
        StatusCode::OK,
        Json(TranslateResponse {
            original: text,
            translated: translation.translated,
            source_lang: translation.source_lang,
            target_lang: translation.target_lang,
            model_used,
        }),
    ))
}

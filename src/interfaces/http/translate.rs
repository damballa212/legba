use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{
            TranslationPlatform, TranslationSourceType,
            service::{self, validate_langs},
        },
    },
    interfaces::http::AppErrorResponse,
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
#[instrument(skip(state, body), name = "http.translate")]
pub async fn translate(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Json(body): Json<TranslateRequest>,
) -> Result<(StatusCode, Json<TranslateResponse>), AppErrorResponse> {
    let text = body.text.trim().to_owned();
    super::validate_text_length(&text)?;
    if text.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "text must not be empty".to_owned(),
        )));
    }

    let (lang_a, lang_b, extra_langs) =
        validate_langs(&body.lang_a, &body.lang_b, &body.extra_langs).map_err(AppErrorResponse)?;

    let req = service::TranslationRequest {
        text: text.clone(),
        lang_a,
        lang_b,
        extra_langs,
        channel_id: crate::core::conversation::api(&guild_id, body.channel_id.as_deref()),
        user_id: body.user_id.clone(),
        display_name: body.username.clone(),
        message_id: None,
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };

    let result = service::translate(&state.config, state.db.as_ref(), &req)
        .await
        .map_err(AppErrorResponse)?;

    if result.translated.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Translation returned empty response".to_owned(),
        )));
    }

    Ok((
        StatusCode::OK,
        Json(TranslateResponse {
            original: text,
            translated: result.translated,
            source_lang: result.source_lang,
            target_lang: result.target_lang,
            model_used: result.model_used,
        }),
    ))
}

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use tracing::instrument;

use crate::{app::AppState, core::chat::answer_bilingual, interfaces::http::AppErrorResponse};

pub use crate::core::chat::ChatResponse;

#[derive(Debug, Deserialize)]
pub struct ChatRequest {
    pub question: String,
    pub lang_a: String,
    pub lang_b: String,
    pub username: Option<String>,
}

/// POST /guilds/{guild_id}/chat
///
/// Answers a question in both channel languages (lang_a and lang_b).
#[instrument(skip(state, body), name = "http.chat")]
pub async fn chat(
    State(state): State<AppState>,
    Path(_guild_id): Path<String>,
    Json(body): Json<ChatRequest>,
) -> Result<(StatusCode, Json<ChatResponse>), AppErrorResponse> {
    super::validate_text_length(&body.question)?;
    let response = answer_bilingual(&state.config, &body.question, &body.lang_a, &body.lang_b)
        .await
        .map_err(AppErrorResponse)?;

    Ok((StatusCode::OK, Json(response)))
}

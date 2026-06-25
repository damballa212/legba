use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Instant;
use tracing::{info, instrument};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        search::tavily_search,
        translation::{ModelSlot, call_with_fallback},
    },
    interfaces::http::ai::AppErrorResponse,
};

#[derive(Debug, Deserialize)]
pub struct ChatRequest {
    pub question: String,
    pub lang_a: String,
    pub lang_b: String,
    pub username: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ChatResponse {
    pub question_a: String,
    pub question_b: String,
    pub answer_a: String,
    pub answer_b: String,
    pub model_used: String,
}

fn lang_label(code: &str) -> &str {
    match code {
        "es" => "Spanish",
        "ja" => "Japanese",
        "ru" => "Russian",
        "en" => "English",
        "pt" => "Portuguese",
        "fr" => "French",
        "de" => "German",
        "zh" => "Chinese",
        "ko" => "Korean",
        _ => code,
    }
}

/// POST /guilds/{guild_id}/chat
///
/// Answers a question in both channel languages (lang_a and lang_b).
#[instrument(skip(state), name = "http.chat")]
pub async fn chat(
    State(state): State<AppState>,
    Path(_guild_id): Path<String>,
    Json(body): Json<ChatRequest>,
) -> Result<(StatusCode, Json<ChatResponse>), AppErrorResponse> {
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features are not enabled. Set AI_ENABLED=true".to_owned(),
        )));
    }

    let api_key = state
        .config
        .translation_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured".to_owned()))?
        .expose_secret()
        .to_owned();

    let fallback_api_key = state
        .config
        .translation_fallback_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());

    let question = body.question.trim().to_owned();
    if question.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "question must not be empty".to_owned(),
        )));
    }

    let la = lang_label(&body.lang_a);
    let lb = lang_label(&body.lang_b);
    let a_code = body.lang_a.to_lowercase();
    let b_code = body.lang_b.to_lowercase();

    // Optional web search context
    let search_context = if let Some(key) = state.config.tavily_api_key.as_ref() {
        tavily_search(key.expose_secret(), &question).await
    } else {
        None
    };

    let search_note = match &search_context {
        Some(ctx) => format!(
            "\n\nCurrent web search results for this question (use these as your primary source):\n{ctx}"
        ),
        None => String::new(),
    };

    let system = format!(
        "You are a helpful assistant embedded in a Discord server where members speak \
         Venezuelan {la} and {lb} (some with Kansai dialect). \
         Answer the user's question concisely AND provide the question in both languages. \
         Keep answers brief and natural — this is chat, not an essay.{search_note} \
         Respond with ONLY valid JSON, no text outside it: \
         {{\"{}\":\"answer in {la}\",\"{}\":\"answer in {lb}\",\
           \"q_{}\":\"question in {la}\",\"q_{}\":\"question in {lb}\"}}",
        a_code, b_code, a_code, b_code,
    );

    let messages: Vec<Value> = vec![
        serde_json::json!({"role": "system", "content": system}),
        serde_json::json!({"role": "user", "content": question}),
    ];

    let started_at = Instant::now();

    let fb2_api_key = state
        .config
        .translation_fallback2_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());
    let fallback2 = state
        .config
        .translation_fallback2_model
        .as_deref()
        .map(|m| ModelSlot {
            model: m,
            base_url: &state.config.translation_fallback2_base_url,
            api_key: &fb2_api_key,
        });

    let (raw, model_used) = call_with_fallback(
        &state.config.translation_model,
        state.config.translation_fallback_model.as_deref(),
        &state.config.translation_base_url,
        &api_key,
        &state.config.ai_base_url,
        &fallback_api_key,
        fallback2.as_ref(),
        &messages,
    )
    .await
    .map_err(AppErrorResponse)?;

    info!(
        model = %model_used,
        latency_ms = started_at.elapsed().as_millis(),
        "chat complete"
    );

    let parsed: Value = serde_json::from_str(raw.trim()).map_err(|_| {
        AppErrorResponse(AppError::Discord(
            "Chat model returned invalid JSON response".to_owned(),
        ))
    })?;

    let answer_a = parsed
        .get(&a_code)
        .and_then(Value::as_str)
        .ok_or_else(|| {
            AppErrorResponse(AppError::Discord(format!(
                "Chat response missing '{a_code}' field"
            )))
        })?
        .trim()
        .to_owned();

    let answer_b = parsed
        .get(&b_code)
        .and_then(Value::as_str)
        .ok_or_else(|| {
            AppErrorResponse(AppError::Discord(format!(
                "Chat response missing '{b_code}' field"
            )))
        })?
        .trim()
        .to_owned();

    let question_a = parsed
        .get(format!("q_{a_code}"))
        .and_then(Value::as_str)
        .unwrap_or(question.as_str())
        .trim()
        .to_owned();

    let question_b = parsed
        .get(format!("q_{b_code}"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();

    Ok((
        StatusCode::OK,
        Json(ChatResponse {
            question_a,
            question_b,
            answer_a,
            answer_b,
            model_used,
        }),
    ))
}

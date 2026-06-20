use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Instant;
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
    interfaces::http::ai::AppErrorResponse,
};


#[derive(Debug, Deserialize)]
pub struct TranslateRequest {
    pub text: String,
    pub lang_a: String,
    pub lang_b: String,
    /// Discord username of the sender (for speaker tracking)
    pub username: Option<String>,
    /// Discord channel ID (for history and speaker context)
    pub channel_id: Option<String>,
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
///
/// Translates text using the configured model with conversation history and
/// speaker context. Falls back to TRANSLATION_FALLBACK_MODEL on error.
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

    // Fallback uses OpenRouter credentials (not the Gemini-specific ones)
    let fallback_api_key = state
        .config
        .openai_api_key
        .as_ref()
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());
    let fallback_base_url = state.config.ai_base_url.clone();

    let started_at = Instant::now();
    let text = body.text.trim().to_owned();
    if text.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "text must not be empty".to_owned(),
        )));
    }

    let lang_a = body.lang_a.to_lowercase();
    let lang_b = body.lang_b.to_lowercase();
    let channel_id = body.channel_id.as_deref().unwrap_or("unknown");

    // Load history and speaker context from DB (if DB available)
    let (history, speakers) = if let Some(pool) = state.db.as_ref() {
        let h = get_history(pool, channel_id).await.unwrap_or_default();
        let s = get_speakers(pool, channel_id).await.unwrap_or_default();
        (h, s)
    } else {
        (vec![], vec![])
    };

    let messages = build_messages(&text, &lang_a, &lang_b, &history, &speakers);

    // Try primary model, fall back if it fails
    let (translated_raw, model_used) = call_with_fallback(
        &state.config.translation_model,
        state.config.translation_fallback_model.as_deref(),
        &state.config.translation_base_url,
        &api_key,
        &fallback_base_url,
        &fallback_api_key,
        &messages,
    )
    .await
    .map_err(AppErrorResponse)?;

    let translated = translated_raw.trim().to_owned();
    if translated.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Translation returned empty response".to_owned(),
        )));
    }

    // Detect source/target based on which language was NOT produced
    // Simple heuristic: if output contains Japanese characters it's JA, else ES
    let (source_lang, target_lang) = detect_langs(&text, &translated, &lang_a, &lang_b);

    info!(
        source = %source_lang,
        target = %target_lang,
        model = %model_used,
        latency_ms = started_at.elapsed().as_millis(),
        "translation complete"
    );

    // Persist history and update speaker asynchronously (don't block response)
    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let channel_id = channel_id.to_owned();
        let text_clone = text.clone();
        let translated_clone = translated.clone();
        let source_lang_clone = source_lang.clone();
        let username = body.username.clone();
        let text_is_unambiguous = is_unambiguous_lang(&text);

        tokio::spawn(async move {
            if let Err(e) = push_history(&pool, &channel_id, &text_clone, &translated_clone).await {
                warn!(error = %e, "failed to save translation history");
            }
            // Only update speaker when the message clearly identifies a language.
            // Short, emoji-only, or mixed messages don't reliably indicate native language.
            if text_is_unambiguous {
                if let Some(uname) = username {
                    if let Err(e) = update_speaker(&pool, &channel_id, &uname, &source_lang_clone).await {
                        warn!(error = %e, "failed to update speaker");
                    }
                }
            }
        });
    }

    Ok((
        StatusCode::OK,
        Json(TranslateResponse {
            original: text,
            translated,
            source_lang,
            target_lang,
            model_used,
        }),
    ))
}

/// Call primary model; on failure try fallback with its own base_url and api_key.
pub(crate) async fn call_with_fallback(
    model: &str,
    fallback_model: Option<&str>,
    base_url: &str,
    api_key: &str,
    fallback_base_url: &str,
    fallback_api_key: &str,
    messages: &[serde_json::Value],
) -> Result<(String, String), AppError> {
    match call_model(model, base_url, api_key, messages).await {
        Ok(text) => Ok((text, model.to_owned())),
        Err(e) => {
            if let Some(fb) = fallback_model {
                warn!(primary = %model, fallback = %fb, error = %e, "primary model failed, trying fallback");
                let text = call_model(fb, fallback_base_url, fallback_api_key, messages).await?;
                Ok((text, fb.to_owned()))
            } else {
                Err(e)
            }
        }
    }
}

pub(crate) fn is_gemini_model(model: &str) -> bool {
    model.starts_with("gemini-")
}

/// Convierte mensajes formato OpenAI → formato nativo Gemini.
/// Mensajes "system" van a system_instruction; "assistant" se renombra a "model".
pub(crate) fn to_gemini_contents(messages: &[Value]) -> (String, Vec<Value>) {
    let mut system_parts: Vec<&str> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();

    for msg in messages {
        let role = msg["role"].as_str().unwrap_or("");
        let content = msg["content"].as_str().unwrap_or("");
        match role {
            "system" => system_parts.push(content),
            "user" => contents.push(serde_json::json!({
                "role": "user",
                "parts": [{"text": content}]
            })),
            "assistant" => contents.push(serde_json::json!({
                "role": "model",
                "parts": [{"text": content}]
            })),
            _ => {}
        }
    }

    (system_parts.join("\n\n"), contents)
}

pub(crate) async fn call_model(
    model: &str,
    base_url: &str,
    api_key: &str,
    messages: &[serde_json::Value],
) -> Result<String, AppError> {
    if is_gemini_model(model) {
        return call_gemini_native(model, api_key, messages).await;
    }

    let payload = serde_json::json!({
        "model": model,
        "messages": messages,
        "max_tokens": 400,
        "temperature": 0.1,
    });

    let url = format!("{}/chat/completions", base_url);
    let t0 = Instant::now();
    let response = Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| AppError::Discord(e.to_string()))?
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            warn!(model = %model, elapsed_ms = t0.elapsed().as_millis(), error = %e, "API call failed/timeout");
            AppError::Discord(e.to_string())
        })?;
    info!(model = %model, api_ms = t0.elapsed().as_millis(), "API response received");

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("Translation API {status}: {body}")));
    }

    let raw: Value = response.json().await?;
    raw["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.trim().to_owned())
        .ok_or_else(|| AppError::Discord("Empty translation response".to_owned()))
}

pub(crate) async fn call_gemini_native(
    model: &str,
    api_key: &str,
    messages: &[Value],
) -> Result<String, AppError> {
    let (system_text, contents) = to_gemini_contents(messages);

    let payload = serde_json::json!({
        "system_instruction": {"parts": [{"text": system_text}]},
        "contents": contents,
        "generationConfig": {
            "maxOutputTokens": 400,
            "temperature": 0.1,
            "thinkingConfig": {"thinkingBudget": 0}
        }
    });

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        model, api_key
    );

    let t0 = Instant::now();
    let response = Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| AppError::Discord(e.to_string()))?
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            warn!(model = %model, elapsed_ms = t0.elapsed().as_millis(), error = %e, "Gemini API failed/timeout");
            AppError::Discord(e.to_string())
        })?;
    info!(model = %model, api_ms = t0.elapsed().as_millis(), "Gemini API response received");

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("Gemini API {status}: {body}")));
    }

    let raw: Value = response.json().await?;
    raw["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .map(|s| s.trim().to_owned())
        .ok_or_else(|| AppError::Discord("Empty Gemini response".to_owned()))
}

fn is_japanese_char(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF)
}

fn is_cyrillic_char(c: char) -> bool {
    matches!(c as u32, 0x0400..=0x04FF)
}

/// Returns true only when the message contains enough unambiguous characters
/// to reliably identify the sender's language. Short messages, emoji-only,
/// or heavily mixed content return false so we don't corrupt the speaker table.
fn is_unambiguous_lang(text: &str) -> bool {
    let japanese: usize = text.chars().filter(|&c| is_japanese_char(c)).count();
    let cyrillic: usize = text.chars().filter(|&c| is_cyrillic_char(c)).count();
    let latin: usize = text.chars().filter(|&c| c.is_ascii_alphabetic()).count();

    let total = japanese + cyrillic + latin;
    if total < 4 {
        return false;
    }

    if japanese >= 2 && latin <= 2 && cyrillic == 0 {
        return true;
    }
    if cyrillic >= 3 && latin <= 2 && japanese == 0 {
        return true;
    }
    if latin >= 4 && japanese == 0 && cyrillic == 0 {
        return true;
    }

    false
}

/// Detect source/target languages from input and output texts.
fn detect_langs(input: &str, output: &str, lang_a: &str, lang_b: &str) -> (String, String) {
    let output_has_japanese = output.chars().any(|c| is_japanese_char(c));
    let output_has_cyrillic = output.chars().any(|c| is_cyrillic_char(c));
    let input_has_japanese = input.chars().any(|c| is_japanese_char(c));
    let input_has_cyrillic = input.chars().any(|c| is_cyrillic_char(c));

    let (src, tgt) = if output_has_japanese {
        ("es", "ja")
    } else if output_has_cyrillic {
        ("es", "ru")
    } else if input_has_japanese {
        ("ja", "es")
    } else if input_has_cyrillic {
        ("ru", "es")
    } else {
        (lang_a.as_ref(), lang_b.as_ref())
    };

    (src.to_owned(), tgt.to_owned())
}

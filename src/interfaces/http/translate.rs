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
            get_history, get_speakers, prompt::build_messages, push_history, update_speaker,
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

    let (translated_raw, model_used) = call_with_fallback(
        &state.config.translation_model,
        state.config.translation_fallback_model.as_deref(),
        &state.config.translation_base_url,
        &api_key,
        &fallback_base_url,
        &fallback_api_key,
        fallback2.as_ref(),
        &messages,
    )
    .await
    .map_err(AppErrorResponse)?;

    // Parse structured JSON response; fall back to raw text + character detection
    let (translated, source_lang, target_lang) =
        parse_translation_response(&translated_raw, &text, &lang_a, &lang_b);

    if translated.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Translation returned empty response".to_owned(),
        )));
    }

    info!(
        source = %source_lang,
        target = %target_lang,
        model = %model_used,
        latency_ms = started_at.elapsed().as_millis(),
        "translation complete"
    );

    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let channel_id = channel_id.to_owned();
        let text_clone = text.clone();
        let translated_clone = translated.clone();
        let source_lang_clone = source_lang.clone();
        let sender_user_id = body.user_id.clone();
        let sender_display_name = body.username.clone().unwrap_or_default();
        let text_is_unambiguous = is_unambiguous_lang(&text);

        tokio::spawn(async move {
            if let Err(e) = push_history(&pool, &channel_id, &text_clone, &translated_clone).await {
                warn!(error = %e, "failed to save translation history");
            }
            if text_is_unambiguous {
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

/// Parse LLM response as JSON {translated, source_lang}. Fall back to raw text + character detection.
pub(crate) fn parse_translation_response(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> (String, String, String) {
    let trimmed = raw.trim();

    // Try JSON parse
    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
        if let Some(translated) = parsed["translated"].as_str() {
            let translated = translated.trim().to_owned();
            let source = parsed["source_lang"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_owned();

            if !translated.is_empty() && !source.is_empty() {
                let target = if source == lang_a {
                    lang_b.to_owned()
                } else {
                    lang_a.to_owned()
                };
                return (translated, source, target);
            }
        }
    }

    // Strip markdown JSON fences if present
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(trimmed)
        .trim();

    if stripped != trimmed {
        if let Ok(parsed) = serde_json::from_str::<Value>(stripped) {
            if let Some(translated) = parsed["translated"].as_str() {
                let translated = translated.trim().to_owned();
                let source = parsed["source_lang"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_owned();

                if !translated.is_empty() && !source.is_empty() {
                    let target = if source == lang_a {
                        lang_b.to_owned()
                    } else {
                        lang_a.to_owned()
                    };
                    return (translated, source, target);
                }
            }
        }
    }

    // Fallback: use raw text as translation, detect language by characters
    warn!(raw = %trimmed, "LLM did not return valid JSON, falling back to character detection");
    let (source, target) = detect_langs_by_chars(input, trimmed, lang_a, lang_b);
    (trimmed.to_owned(), source, target)
}

pub(crate) struct ModelSlot<'a> {
    pub model: &'a str,
    pub base_url: &'a str,
    pub api_key: &'a str,
}

/// Call primary model; on failure try fallback1, then fallback2.
pub(crate) async fn call_with_fallback(
    model: &str,
    fallback_model: Option<&str>,
    base_url: &str,
    api_key: &str,
    fallback_base_url: &str,
    fallback_api_key: &str,
    fallback2: Option<&ModelSlot<'_>>,
    messages: &[serde_json::Value],
) -> Result<(String, String), AppError> {
    match call_model(model, base_url, api_key, messages).await {
        Ok(text) => return Ok((text, model.to_owned())),
        Err(e) => {
            if let Some(fb) = fallback_model {
                warn!(primary = %model, fallback = %fb, error = %e, "primary failed, trying fallback1");
                match call_model(fb, fallback_base_url, fallback_api_key, messages).await {
                    Ok(text) => return Ok((text, fb.to_owned())),
                    Err(e2) => {
                        if let Some(fb2) = fallback2 {
                            warn!(fallback1 = %fb, fallback2 = %fb2.model, error = %e2, "fallback1 failed, trying fallback2");
                            let text =
                                call_model(fb2.model, fb2.base_url, fb2.api_key, messages).await?;
                            return Ok((text, fb2.model.to_owned()));
                        }
                        return Err(e2);
                    }
                }
            }
            if let Some(fb2) = fallback2 {
                warn!(primary = %model, fallback2 = %fb2.model, error = %e, "primary failed, trying fallback2");
                let text = call_model(fb2.model, fb2.base_url, fb2.api_key, messages).await?;
                return Ok((text, fb2.model.to_owned()));
            }
            Err(e)
        }
    }
}

pub(crate) fn is_gemini_model(model: &str) -> bool {
    model.starts_with("gemini-")
}

fn is_reasoning_model(model: &str) -> bool {
    model.starts_with("gpt-5") || model.starts_with("o3") || model.starts_with("o4")
}

fn normalize_supported_lang(value: &str) -> Option<String> {
    let cleaned = value
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}'))
        .collect::<String>()
        .to_lowercase()
        .replace('_', "-");
    let code = match cleaned.as_str() {
        "es" | "spanish" | "espanol" | "español" => "es",
        "ja" | "japanese" | "japones" | "japonés" => "ja",
        "ru" | "russian" | "ruso" | "русский" => "ru",
        "ky" | "kyrgyz" | "kirghiz" => "ky",
        "en" | "english" | "ingles" | "inglés" => "en",
        "pt" | "portuguese" | "portugues" | "portugués" => "pt",
        "fr" | "french" | "frances" | "francés" => "fr",
        "de" | "german" | "aleman" | "alemán" => "de",
        "zh" | "chinese" | "chino" => "zh",
        "ko" | "korean" | "coreano" => "ko",
        _ => cleaned.split('-').next().filter(|base| {
            matches!(
                *base,
                "es" | "ja" | "ru" | "ky" | "en" | "pt" | "fr" | "de" | "zh" | "ko"
            )
        })?,
    };
    Some(code.to_owned())
}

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

fn to_reasoning_messages(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .map(|msg| {
            if msg["role"].as_str() == Some("system") {
                serde_json::json!({
                    "role": "developer",
                    "content": msg["content"]
                })
            } else {
                msg.clone()
            }
        })
        .collect()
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

    let payload = if is_reasoning_model(model) {
        serde_json::json!({
            "model": model,
            "messages": to_reasoning_messages(messages),
            "max_completion_tokens": 2000,
            "reasoning_effort": "low",
        })
    } else {
        serde_json::json!({
            "model": model,
            "messages": messages,
            "max_tokens": 400,
            "temperature": 0.1,
        })
    };

    let timeout_secs = if is_reasoning_model(model) { 8 } else { 5 };
    let url = format!("{}/chat/completions", base_url);
    let t0 = Instant::now();
    let response = Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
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
        return Err(AppError::Discord(format!(
            "Translation API {status}: {body}"
        )));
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
            "responseMimeType": "application/json",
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
/// to reliably identify the sender's language.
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

/// Fallback character-based language detection when JSON parsing fails.
fn detect_langs_by_chars(
    input: &str,
    output: &str,
    lang_a: &str,
    lang_b: &str,
) -> (String, String) {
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
        (lang_a, lang_b)
    };

    (src.to_owned(), tgt.to_owned())
}

#[cfg(test)]
mod tests {
    use super::normalize_supported_lang;

    #[test]
    fn normalize_supported_lang_accepts_iso_and_aliases() {
        assert_eq!(normalize_supported_lang("es").as_deref(), Some("es"));
        assert_eq!(normalize_supported_lang("ru").as_deref(), Some("ru"));
        assert_eq!(normalize_supported_lang("Russian").as_deref(), Some("ru"));
        assert_eq!(
            normalize_supported_lang("\u{2060}ruso").as_deref(),
            Some("ru")
        );
        assert_eq!(normalize_supported_lang("ru-RU").as_deref(), Some("ru"));
    }

    #[test]
    fn normalize_supported_lang_rejects_channel_names() {
        assert_eq!(normalize_supported_lang("\u{2060}ruso-espanol"), None);
    }
}

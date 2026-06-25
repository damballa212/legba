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

#[derive(Debug, Clone)]
pub(crate) struct ParsedTranslation {
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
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

/// Parse LLM response as JSON {translated, source_lang}. Fall back to raw text + character detection.
pub(crate) fn parse_translation_response(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> (String, String, String) {
    let trimmed = raw.trim();

    // Try JSON parse
    if let Some(parsed) = parsed_translation_from_json(trimmed, lang_a, lang_b) {
        return parsed;
    }

    // Strip markdown JSON fences if present
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(trimmed)
        .trim();

    if stripped != trimmed
        && let Some(parsed) = parsed_translation_from_json(stripped, lang_a, lang_b)
    {
        return parsed;
    }

    // Fallback: use raw text as translation, detect language by characters
    warn!(raw = %trimmed, "LLM did not return valid JSON, falling back to character detection");
    let (source, target) = detect_langs_by_chars(input, trimmed, lang_a, lang_b);
    (trimmed.to_owned(), source, target)
}

fn parsed_translation_from_json(
    raw: &str,
    lang_a: &str,
    lang_b: &str,
) -> Option<(String, String, String)> {
    let parsed = serde_json::from_str::<Value>(raw).ok()?;
    let translated = parsed["translated"].as_str()?.trim().to_owned();
    let source = parsed["source_lang"].as_str()?.trim().to_owned();

    if translated.is_empty() || source.is_empty() {
        return None;
    }

    let target = if source == lang_a {
        lang_b.to_owned()
    } else {
        lang_a.to_owned()
    };
    Some((translated, source, target))
}

pub(crate) fn parse_and_validate_translation_response(
    raw: &str,
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<ParsedTranslation, String> {
    let (translated, source_lang, target_lang) =
        parse_translation_response(raw, input, lang_a, lang_b);
    validate_translation_result(
        input,
        &translated,
        &source_lang,
        &target_lang,
        lang_a,
        lang_b,
    )?;
    Ok(ParsedTranslation {
        translated,
        source_lang,
        target_lang,
    })
}

pub(crate) fn validate_translation_result(
    input: &str,
    translated: &str,
    source_lang: &str,
    target_lang: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<(), String> {
    let translated = translated.trim();
    if translated.is_empty() {
        return Err("translation is empty".to_owned());
    }

    if source_lang == target_lang {
        return Err(format!(
            "source and target languages are identical: {source_lang}"
        ));
    }

    if target_lang != lang_a && target_lang != lang_b {
        return Err(format!(
            "target language '{target_lang}' is not in channel pair"
        ));
    }

    if dominant_lang_by_script(input, lang_a, lang_b) == Some(target_lang.to_owned()) {
        return Err(format!(
            "input already appears to be in target language '{target_lang}'"
        ));
    }

    match expected_output_script(target_lang) {
        ExpectedScript::Cyrillic if !has_cyrillic(translated) => {
            return Err("expected Cyrillic output for Russian target".to_owned());
        }
        ExpectedScript::Japanese if !has_japanese(translated) => {
            return Err("expected Japanese output for Japanese target".to_owned());
        }
        ExpectedScript::Latin if has_cyrillic(translated) || has_japanese(translated) => {
            return Err("expected Latin-script output for Spanish target".to_owned());
        }
        ExpectedScript::Latin => {}
        ExpectedScript::Any => {}
        _ => {}
    }

    if let Some(input_lang) = dominant_lang_by_script(input, lang_a, lang_b)
        && dominant_lang_by_script(translated, lang_a, lang_b).as_deref()
            == Some(input_lang.as_str())
    {
        return Err(format!(
            "translation appears to remain in source language '{input_lang}'"
        ));
    }

    Ok(())
}

pub(crate) struct ModelSlot<'a> {
    pub model: &'a str,
    pub base_url: &'a str,
    pub api_key: &'a str,
}

/// Call primary model; on failure try fallback1, then fallback2.
#[allow(clippy::too_many_arguments)]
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
        Ok(text) => Ok((text, model.to_owned())),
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

#[allow(clippy::too_many_arguments)]
pub(crate) async fn call_translation_with_fallback(
    model: &str,
    fallback_model: Option<&str>,
    base_url: &str,
    api_key: &str,
    fallback_base_url: &str,
    fallback_api_key: &str,
    fallback2: Option<&ModelSlot<'_>>,
    messages: &[serde_json::Value],
    input: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<(ParsedTranslation, String), AppError> {
    let mut errors: Vec<String> = Vec::new();

    match call_model(model, base_url, api_key, messages).await {
        Ok(raw) => match parse_and_validate_translation_response(&raw, input, lang_a, lang_b) {
            Ok(parsed) => return Ok((parsed, model.to_owned())),
            Err(error) => {
                warn!(model = %model, error = %error, "primary returned invalid translation");
                errors.push(format!("{model}: {error}"));
            }
        },
        Err(error) => {
            warn!(model = %model, error = %error, "primary translation call failed");
            errors.push(format!("{model}: {error}"));
        }
    }

    if let Some(fb) = fallback_model {
        match call_model(fb, fallback_base_url, fallback_api_key, messages).await {
            Ok(raw) => match parse_and_validate_translation_response(&raw, input, lang_a, lang_b) {
                Ok(parsed) => return Ok((parsed, fb.to_owned())),
                Err(error) => {
                    warn!(model = %fb, error = %error, "fallback1 returned invalid translation");
                    errors.push(format!("{fb}: {error}"));
                }
            },
            Err(error) => {
                warn!(model = %fb, error = %error, "fallback1 translation call failed");
                errors.push(format!("{fb}: {error}"));
            }
        }
    }

    if let Some(fb2) = fallback2 {
        match call_model(fb2.model, fb2.base_url, fb2.api_key, messages).await {
            Ok(raw) => {
                let parsed = parse_and_validate_translation_response(&raw, input, lang_a, lang_b)
                    .map_err(|error| {
                    AppError::Discord(format!(
                        "All translation models returned invalid output; last error: {}",
                        error
                    ))
                })?;
                return Ok((parsed, fb2.model.to_owned()));
            }
            Err(error) => return Err(error),
        }
    }

    Err(AppError::Discord(format!(
        "All translation models failed or returned invalid output{}",
        if errors.is_empty() {
            String::new()
        } else {
            format!("; errors: {}", errors.join(" | "))
        }
    )))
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

fn has_japanese(text: &str) -> bool {
    text.chars().any(is_japanese_char)
}

fn has_cyrillic(text: &str) -> bool {
    text.chars().any(is_cyrillic_char)
}

enum ExpectedScript {
    Cyrillic,
    Japanese,
    Latin,
    Any,
}

fn expected_output_script(lang: &str) -> ExpectedScript {
    match lang {
        "ru" | "ky" => ExpectedScript::Cyrillic,
        "ja" => ExpectedScript::Japanese,
        "es" | "en" | "pt" | "fr" | "de" => ExpectedScript::Latin,
        _ => ExpectedScript::Any,
    }
}

fn dominant_lang_by_script(text: &str, lang_a: &str, lang_b: &str) -> Option<String> {
    let japanese = text.chars().filter(|&c| is_japanese_char(c)).count();
    let cyrillic = text.chars().filter(|&c| is_cyrillic_char(c)).count();
    let latin = text.chars().filter(|&c| c.is_ascii_alphabetic()).count();

    if japanese >= 2 && japanese > cyrillic && japanese > latin / 2 {
        return Some("ja".to_owned());
    }
    if cyrillic >= 3 && cyrillic > japanese && cyrillic > latin / 2 {
        return Some(
            if lang_a == "ky" || lang_b == "ky" {
                "ky"
            } else {
                "ru"
            }
            .to_owned(),
        );
    }
    if latin >= 4 && japanese == 0 && cyrillic == 0 && (lang_a == "es" || lang_b == "es") {
        return Some("es".to_owned());
    }

    None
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
    let output_has_japanese = output.chars().any(is_japanese_char);
    let output_has_cyrillic = output.chars().any(is_cyrillic_char);
    let input_has_japanese = input.chars().any(is_japanese_char);
    let input_has_cyrillic = input.chars().any(is_cyrillic_char);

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
    use super::{
        normalize_supported_lang, parse_translation_response, validate_translation_result,
    };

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

    #[test]
    fn validation_rejects_spanish_output_for_spanish_to_russian() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"Jaja, no pasa nada, olvidémoslo","source_lang":"es"}"#,
            "Хаха да ладно, забудем",
            "es",
            "ru",
        );

        assert_eq!(source_lang, "es");
        assert_eq!(target_lang, "ru");
        assert!(
            validate_translation_result(
                "Хаха да ладно, забудем",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "ru"
            )
            .is_err()
        );
    }

    #[test]
    fn validation_accepts_spanish_practice_translated_back_to_russian() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"Хаха, всё нормально, забудем","source_lang":"es"}"#,
            "Jaja, no pasa nada, olvidémoslo",
            "es",
            "ru",
        );

        assert_eq!(source_lang, "es");
        assert_eq!(target_lang, "ru");
        assert!(
            validate_translation_result(
                "Jaja, no pasa nada, olvidémoslo",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "ru"
            )
            .is_ok()
        );
    }

    #[test]
    fn validation_rejects_japanese_output_for_japanese_to_spanish() {
        let (translated, source_lang, target_lang) = parse_translation_response(
            r#"{"translated":"もしその時がきたら","source_lang":"ja"}"#,
            "もしその時がきたら",
            "es",
            "ja",
        );

        assert_eq!(source_lang, "ja");
        assert_eq!(target_lang, "es");
        assert!(
            validate_translation_result(
                "もしその時がきたら",
                &translated,
                &source_lang,
                &target_lang,
                "es",
                "ja"
            )
            .is_err()
        );
    }
}

use reqwest::Client;
use serde_json::Value;
use std::time::Instant;
use tracing::{info, warn};

use crate::core::{
    errors::AppError,
    translation::validation::{ParsedTranslation, parse_and_validate_translation_response},
};

pub struct ModelSlot<'a> {
    pub model: &'a str,
    pub base_url: &'a str,
    pub api_key: &'a str,
}

#[allow(clippy::too_many_arguments)]
pub async fn call_with_fallback(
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
pub async fn call_translation_with_fallback(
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

    match call_translation_model(model, base_url, api_key, messages).await {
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
        match call_translation_model(fb, fallback_base_url, fallback_api_key, messages).await {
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
        match call_translation_model(fb2.model, fb2.base_url, fb2.api_key, messages).await {
            Ok(raw) => {
                let parsed = parse_and_validate_translation_response(&raw, input, lang_a, lang_b)
                    .map_err(|error| {
                    AppError::Discord(format!(
                        "All translation models returned invalid output; last error: {error}"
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

pub fn is_gemini_model(model: &str) -> bool {
    model.starts_with("gemini-")
}

fn is_reasoning_model(model: &str) -> bool {
    model.starts_with("gpt-5") || model.starts_with("o3") || model.starts_with("o4")
}

pub fn to_gemini_contents(messages: &[Value]) -> (String, Vec<Value>) {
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

fn translation_json_schema() -> Value {
    serde_json::json!({
        "type": "json_schema",
        "json_schema": {
            "name": "translation",
            "strict": true,
            "schema": {
                "type": "object",
                "properties": {
                    "translated": { "type": "string", "description": "The translated text" },
                    "source_lang": { "type": "string", "description": "Detected ISO 639-1 source language code" }
                },
                "required": ["translated", "source_lang"],
                "additionalProperties": false
            }
        }
    })
}

fn gemini_translation_schema() -> Value {
    serde_json::json!({
        "type": "OBJECT",
        "properties": {
            "translated": { "type": "STRING" },
            "source_lang": { "type": "STRING" }
        },
        "required": ["translated", "source_lang"]
    })
}

async fn call_translation_model(
    model: &str,
    base_url: &str,
    api_key: &str,
    messages: &[serde_json::Value],
) -> Result<String, AppError> {
    if is_gemini_model(model) {
        return call_gemini_translation(model, api_key, messages).await;
    }

    let payload = if is_reasoning_model(model) {
        serde_json::json!({
            "model": model,
            "messages": to_reasoning_messages(messages),
            "max_completion_tokens": 2000,
            "reasoning_effort": "low",
            "response_format": translation_json_schema(),
        })
    } else {
        serde_json::json!({
            "model": model,
            "messages": messages,
            "max_tokens": 400,
            "temperature": 0.1,
            "response_format": translation_json_schema(),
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
            warn!(model = %model, elapsed_ms = t0.elapsed().as_millis(), error = %e, "translation API call failed/timeout");
            AppError::Discord(e.to_string())
        })?;
    info!(model = %model, api_ms = t0.elapsed().as_millis(), "translation API response received");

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

async fn call_gemini_translation(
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
            "responseSchema": gemini_translation_schema(),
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
            warn!(model = %model, elapsed_ms = t0.elapsed().as_millis(), error = %e, "Gemini translation API failed/timeout");
            AppError::Discord(e.to_string())
        })?;
    info!(model = %model, api_ms = t0.elapsed().as_millis(), "Gemini translation API response received");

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

pub async fn call_model(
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

pub async fn call_gemini_native(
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

use reqwest::Client;
use serde_json::Value;
use std::time::Instant;
use tracing::{info, warn};

use crate::core::{
    config::{AppConfig, provider_url},
    errors::AppError,
    translation::validation::{ParsedTranslation, parse_and_validate_translation_response},
};

#[derive(Clone, Copy)]
pub struct ModelSlot<'a> {
    pub model: &'a str,
    pub base_url: &'a str,
    pub api_key: &'a str,
}

pub(crate) struct Providers<'a>(Vec<ModelSlot<'a>>);

impl<'a> Providers<'a> {
    pub(crate) fn resolve(config: &'a AppConfig) -> Result<Self, AppError> {
        let key = config.translation_key().ok_or_else(|| {
            AppError::Config(
                "Translation requires a valid endpoint and a key for its origin".to_owned(),
            )
        })?;
        let mut slots = vec![ModelSlot {
            model: &config.translation_model,
            base_url: &config.translation_base_url,
            api_key: key.expose_secret(),
        }];
        for (model, base_url, explicit) in [
            (
                &config.translation_fallback_model,
                &config.translation_fallback_base_url,
                &config.translation_fallback_api_key,
            ),
            (
                &config.translation_fallback2_model,
                &config.translation_fallback2_base_url,
                &config.translation_fallback2_api_key,
            ),
        ] {
            let Some(model) = model else { continue };
            let Some(key) = config.fallback_key(base_url, explicit.as_ref()) else {
                warn!("Skipping fallback without a valid endpoint and matching key");
                continue;
            };
            slots.push(ModelSlot {
                model,
                base_url,
                api_key: key.expose_secret(),
            });
        }
        Ok(Self(slots))
    }

    pub(crate) async fn chat(&self, messages: &[Value]) -> Result<(String, String), AppError> {
        self.run(messages, false, Ok).await
    }

    pub(crate) async fn translate(
        &self,
        messages: &[Value],
        input: &str,
        lang_a: &str,
        lang_b: &str,
    ) -> Result<(ParsedTranslation, String), AppError> {
        self.run(messages, true, |raw| {
            parse_and_validate_translation_response(&raw, input, lang_a, lang_b)
                .map_err(|_| AppError::Discord("Invalid translation output".to_owned()))
        })
        .await
    }

    async fn run<T>(
        &self,
        messages: &[Value],
        translation: bool,
        parse: impl Fn(String) -> Result<T, AppError>,
    ) -> Result<(T, String), AppError> {
        let mut last = AppError::Config("No provider configured".to_owned());
        for slot in &self.0 {
            match request(*slot, messages, translation).await.and_then(&parse) {
                Ok(value) => return Ok((value, slot.model.to_owned())),
                Err(error) => {
                    warn!(error = %error, "Provider request failed");
                    last = error;
                }
            }
        }
        Err(last)
    }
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
    let primary = ModelSlot {
        model,
        base_url,
        api_key,
    };
    let first = fallback_model.map(|model| ModelSlot {
        model,
        base_url: fallback_base_url,
        api_key: fallback_api_key,
    });
    let slots = [Some(primary), first, fallback2.copied()];
    let providers = Providers(slots.into_iter().flatten().collect());
    providers.chat(messages).await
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
    let primary = ModelSlot {
        model,
        base_url,
        api_key,
    };
    let first = fallback_model.map(|model| ModelSlot {
        model,
        base_url: fallback_base_url,
        api_key: fallback_api_key,
    });
    let slots = [Some(primary), first, fallback2.copied()];
    let providers = Providers(slots.into_iter().flatten().collect());
    providers.translate(messages, input, lang_a, lang_b).await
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

pub async fn call_model(
    model: &str,
    base_url: &str,
    api_key: &str,
    messages: &[serde_json::Value],
) -> Result<String, AppError> {
    request(
        ModelSlot {
            model,
            base_url,
            api_key,
        },
        messages,
        false,
    )
    .await
}

const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

pub async fn call_gemini_native(
    model: &str,
    api_key: &str,
    messages: &[Value],
) -> Result<String, AppError> {
    request(
        ModelSlot {
            model,
            base_url: GEMINI_BASE,
            api_key,
        },
        messages,
        false,
    )
    .await
}

fn invalid_endpoint() -> AppError {
    AppError::Config("Invalid provider endpoint or model".to_owned())
}

fn endpoint(slot: ModelSlot<'_>) -> Result<(reqwest::Url, bool), AppError> {
    let mut url = provider_url(slot.base_url).ok_or_else(invalid_endpoint)?;
    let path = url.path().trim_end_matches('/');
    let native = url.scheme() == "https"
        && url.host_str() == Some("generativelanguage.googleapis.com")
        && url.port().is_none()
        && matches!(path, "" | "/v1beta" | "/v1")
        && is_gemini_model(slot.model);
    if native && path.is_empty() {
        url.set_path("/v1beta");
    }
    {
        let mut segments = url.path_segments_mut().map_err(|_| invalid_endpoint())?;
        segments.pop_if_empty();
        if native {
            if !slot
                .model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
            {
                return Err(invalid_endpoint());
            }
            segments
                .push("models")
                .push(&format!("{}:generateContent", slot.model));
        } else {
            segments.extend(["chat", "completions"]);
        }
    }
    Ok((url, native))
}

async fn request(
    slot: ModelSlot<'_>,
    messages: &[Value],
    translation: bool,
) -> Result<String, AppError> {
    let (url, native) = endpoint(slot)?;
    let model = slot.model;
    let mut payload = if native {
        let (system_text, contents) = to_gemini_contents(messages);
        serde_json::json!({
            "system_instruction": {"parts": [{"text": system_text}]},
            "contents": contents,
            "generationConfig": {
                "maxOutputTokens": 400,
                "temperature": 0.1,
                "responseMimeType": "application/json",
                "thinkingConfig": {"thinkingBudget": 0}
            }
        })
    } else if is_reasoning_model(model) {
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

    if translation {
        if native {
            payload["generationConfig"]["responseSchema"] = gemini_translation_schema();
        } else {
            payload["response_format"] = translation_json_schema();
        }
    }
    let timeout_secs = if is_reasoning_model(model) { 8 } else { 5 };
    let t0 = Instant::now();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .build()
        .map_err(|_| AppError::Discord("Provider client unavailable".to_owned()))?;
    let response = authenticated(&client, url, native, slot.api_key)?
        .json(&payload)
        .send()
        .await
        .map_err(|_| AppError::Discord("Provider request failed".to_owned()))?;
    info!(
        api_ms = t0.elapsed().as_millis(),
        "Provider response received"
    );
    if !response.status().is_success() {
        return Err(AppError::Discord(format!(
            "Provider HTTP {}",
            response.status().as_u16()
        )));
    }
    let raw: Value = response
        .json()
        .await
        .map_err(|_| AppError::Discord("Invalid provider response".to_owned()))?;
    let content = if native {
        &raw["candidates"][0]["content"]["parts"][0]["text"]
    } else {
        &raw["choices"][0]["message"]["content"]
    };
    content
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::Discord("Empty provider response".to_owned()))
}

fn authenticated(
    client: &Client,
    url: reqwest::Url,
    native: bool,
    key: &str,
) -> Result<reqwest::RequestBuilder, AppError> {
    let request = client.post(url);
    if !native {
        return Ok(request.bearer_auth(key));
    }
    let mut value = reqwest::header::HeaderValue::from_str(key)
        .map_err(|_| AppError::Config("Invalid provider key".to_owned()))?;
    value.set_sensitive(true);
    Ok(request.header("x-goog-api-key", value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_gemini_uses_a_sensitive_header() {
        let slot = ModelSlot {
            base_url: GEMINI_BASE,
            model: "gemini-test",
            api_key: "fixture",
        };
        let (url, native) = endpoint(slot).unwrap();
        assert!(native);
        let request = authenticated(&Client::new(), url, native, slot.api_key)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(
            request.url().path(),
            "/v1beta/models/gemini-test:generateContent"
        );
        assert!(request.url().query().is_none());
        let header = &request.headers()["x-goog-api-key"];
        assert_eq!(header, "fixture");
        assert!(header.is_sensitive());
        assert!(!request.headers().contains_key("authorization"));
        assert!(
            endpoint(ModelSlot {
                model: "gemini-../bad",
                ..slot
            })
            .is_err()
        );
    }
}

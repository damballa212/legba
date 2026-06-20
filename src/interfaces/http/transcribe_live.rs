use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{info, instrument, warn};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{push_history, update_speaker},
    },
    interfaces::http::ai::AppErrorResponse,
};

#[derive(Debug, Deserialize)]
pub struct TranscribeLiveRequest {
    /// Base64-encoded WAV audio (16 kHz mono, from voice channel).
    pub audio_b64: String,
    pub mime_type: String,
    pub lang_a: String,
    pub lang_b: String,
    pub username: Option<String>,
    pub user_id: Option<String>,
    pub channel_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TranscribeLiveResponse {
    pub transcript: String,
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
}

/// POST /guilds/{guild_id}/transcribe-live
///
/// Transcribes and translates a pre-encoded audio chunk from a live voice
/// channel. The caller (Python cog) is responsible for silence detection,
/// chunking, and posting the result as a text embed. No TTS here.
#[instrument(skip(state, body), name = "http.transcribe_live")]
pub async fn transcribe_live(
    State(state): State<AppState>,
    Path(_guild_id): Path<String>,
    Json(body): Json<TranscribeLiveRequest>,
) -> Result<(StatusCode, Json<TranscribeLiveResponse>), AppErrorResponse> {
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features not enabled".to_owned(),
        )));
    }

    if body.audio_b64.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "audio_b64 is empty".to_owned(),
        )));
    }

    let gemini_key = state
        .config
        .translation_api_key
        .as_ref()
        .ok_or_else(|| AppError::Config("TRANSLATION_API_KEY not configured".to_owned()))?
        .expose_secret()
        .to_owned();

    let lang_a = body.lang_a.to_lowercase();
    let lang_b = body.lang_b.to_lowercase();
    let channel_id = body
        .channel_id
        .clone()
        .unwrap_or_else(|| "unknown".to_owned());

    info!(mime = %body.mime_type, user = ?body.username, "live transcription chunk");

    let tx = call_with_fallback(
        &gemini_key,
        &state.config.translation_model,
        &body.audio_b64,
        &body.mime_type,
        &lang_a,
        &lang_b,
        state
            .config
            .openai_api_key
            .as_ref()
            .map(|k| k.expose_secret()),
        &state.config.ai_base_url,
        &state.config.transcription_fallback_model,
    )
    .await
    .map_err(AppErrorResponse)?;

    if tx.transcript.trim().is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "Empty transcription result".to_owned(),
        )));
    }

    info!(transcript = %tx.transcript, source = %tx.source_lang, "live transcription done");

    // Persist asynchronously
    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let transcript = tx.transcript.clone();
        let translated = tx.translated.clone();
        let source_lang = tx.source_lang.clone();
        let sender_user_id = body.user_id.clone();
        let sender_display_name = body.username.clone().unwrap_or_default();

        tokio::spawn(async move {
            if let Err(e) = push_history(&pool, &channel_id, &transcript, &translated).await {
                warn!(error = %e, "failed to save live history");
            }
            if let Some(uid) = sender_user_id {
                if let Err(e) = update_speaker(&pool, &channel_id, &uid, &sender_display_name, &source_lang).await {
                    warn!(error = %e, "failed to update live speaker");
                }
            }
        });
    }

    Ok((
        StatusCode::OK,
        Json(TranscribeLiveResponse {
            transcript: tx.transcript,
            translated: tx.translated,
            source_lang: tx.source_lang,
            target_lang: tx.target_lang,
        }),
    ))
}

/// Try Gemini first; on 429 rate-limit, fall back to OpenRouter.
#[allow(clippy::too_many_arguments)]
async fn call_with_fallback(
    gemini_key: &str,
    gemini_model: &str,
    audio_b64: &str,
    mime_type: &str,
    lang_a: &str,
    lang_b: &str,
    openrouter_key: Option<&str>,
    openrouter_base: &str,
    fallback_model: &str,
) -> Result<GeminiResponse, AppError> {
    match call_gemini(
        gemini_key,
        gemini_model,
        audio_b64,
        mime_type,
        lang_a,
        lang_b,
    )
    .await
    {
        Ok(tx) => Ok(tx),
        Err(AppError::Discord(ref msg)) if msg.contains("429") => {
            warn!(model = %gemini_model, "Gemini rate-limited (429), trying OpenRouter fallback");
            if let Some(key) = openrouter_key {
                call_openrouter(
                    key,
                    openrouter_base,
                    fallback_model,
                    audio_b64,
                    mime_type,
                    lang_a,
                    lang_b,
                )
                .await
            } else {
                Err(AppError::Config(
                    "Gemini rate-limited and no OpenRouter key configured".to_owned(),
                ))
            }
        }
        Err(e) => Err(e),
    }
}

async fn call_gemini(
    api_key: &str,
    model: &str,
    audio_b64: &str,
    mime_type: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<GeminiResponse, AppError> {
    let prompt = build_prompt(lang_a, lang_b);

    let payload = json!({
        "contents": [{
            "parts": [
                {"text": prompt},
                {"inlineData": {"mimeType": mime_type, "data": audio_b64}}
            ]
        }],
        "generationConfig": {
            "temperature": 0.0,
            "maxOutputTokens": 220,
            "responseMimeType": "application/json"
        }
    });

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        model, api_key
    );

    let resp = Client::new().post(&url).json(&payload).send().await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("Gemini live {status}: {body}")));
    }

    let raw: Value = resp.json().await?;
    let content = raw["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .ok_or_else(|| AppError::Discord("Empty Gemini response".to_owned()))?;

    serde_json::from_str(content.trim())
        .map_err(|e| AppError::Discord(format!("Parse error: {e}\nRaw: {content}")))
}

/// Call an OpenAI-compatible multimodal endpoint (e.g. OpenRouter) with audio.
async fn call_openrouter(
    api_key: &str,
    base_url: &str,
    model: &str,
    audio_b64: &str,
    mime_type: &str,
    lang_a: &str,
    lang_b: &str,
) -> Result<GeminiResponse, AppError> {
    let prompt = build_prompt(lang_a, lang_b);
    let data_url = format!("data:{mime_type};base64,{audio_b64}");

    let payload = json!({
        "model": model,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": prompt},
                {"type": "image_url", "image_url": {"url": data_url}}
            ]
        }],
        "temperature": 0.0,
        "max_tokens": 220
    });

    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));

    let resp = Client::new()
        .post(&url)
        .bearer_auth(api_key)
        .json(&payload)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!(
            "OpenRouter live {status}: {body}"
        )));
    }

    let raw: Value = resp.json().await?;
    let content = raw["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AppError::Discord("Empty OpenRouter response".to_owned()))?;

    // Strip possible markdown code fences
    let clean = content
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    serde_json::from_str(clean)
        .map_err(|e| AppError::Discord(format!("OpenRouter parse error: {e}\nRaw: {content}")))
}

fn build_prompt(lang_a: &str, lang_b: &str) -> String {
    format!(
        "You transcribe one short live voice chunk and translate it.\n\
         \n\
         Rules:\n\
         - Transcribe only words actually present in the audio.\n\
         - Do not answer the speaker.\n\
         - Do not continue a conversation.\n\
         - Do not invent greetings, fillers, names, slang, or context.\n\
         - Do not paraphrase the transcript.\n\
         - Do not clean up, summarize, correct grammar, or complete unfinished phrases.\n\
         - Preserve filler words, address terms, loanwords, and code-switching exactly when heard, including words like \"bro\", \"mano\", \"pana\", \"eh\", and \"este\".\n\
         - If the audio is silent, noisy, clipped, too short, or uncertain, return empty transcript and translated fields.\n\
         - Source language must be exactly \"{lang_a}\" or \"{lang_b}\".\n\
         - Target language must be the other one.\n\
         - Translate the meaning directly. Spanish \"ya comiste?\" means \"have you eaten yet?\", not \"how are you?\".\n\
         - Preserve Spanish question words. Spanish \"que hora es alla?\" means \"what time is it there?\", not \"it is time to go there\".\n\
         - If only part of a sentence is heard, return only the words heard. Do not infer the missing words.\n\
         \n\
         Return ONLY valid JSON, no markdown:\n\
         {{\"transcript\":\"...\",\"source_lang\":\"{lang_a}_or_{lang_b}\",\"target_lang\":\"{lang_a}_or_{lang_b}\",\"translated\":\"...\"}}\n\
         \n\
         Empty result JSON:\n\
         {{\"transcript\":\"\",\"source_lang\":\"{lang_a}\",\"target_lang\":\"{lang_b}\",\"translated\":\"\"}}"
    )
}

#[derive(Debug, serde::Deserialize)]
struct GeminiResponse {
    transcript: String,
    source_lang: String,
    target_lang: String,
    translated: String,
}

#[cfg(test)]
mod tests {
    use super::build_prompt;

    #[test]
    fn live_prompt_is_literal_and_rejects_uncertain_audio() {
        let prompt = build_prompt("es", "ja");

        assert!(prompt.contains("Do not answer the speaker"));
        assert!(prompt.contains("If the audio is silent, noisy, clipped, too short, or uncertain"));
        assert!(prompt.contains("Spanish \"ya comiste?\" means \"have you eaten yet?\""));
        assert!(prompt.contains("including words like \"bro\""));
        assert!(prompt.contains("Spanish \"que hora es alla?\" means \"what time is it there?\""));
        assert!(!prompt.contains("natural, colloquial tone"));
        assert!(!prompt.contains("Venezuelan Spanish slang"));
    }
}

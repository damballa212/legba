use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tracing::{info, instrument, warn};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{push_history, update_speaker},
    },
    interfaces::http::ai::AppErrorResponse,
};

const TTS_MODEL: &str = "gemini-3.1-flash-tts-preview";
const WAVEFORM_SAMPLES: usize = 256;

#[derive(Debug, Deserialize)]
pub struct TranscribeRequest {
    pub audio_url: String,
    pub mime_type: String,
    pub lang_a: String,
    pub lang_b: String,
    pub username: Option<String>,
    pub user_id: Option<String>,
    pub channel_id: Option<String>,
    pub message_id: Option<String>,
    #[serde(default)]
    pub extra_langs: Vec<String>,
}

/// Lean response — only text. Audio is posted to Discord asynchronously.
#[derive(Debug, Serialize)]
pub struct TranscribeResponse {
    pub transcript: String,
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
}

/// POST /guilds/{guild_id}/transcribe
///
/// Fast path: downloads audio, transcribes+translates, returns text immediately.
/// TTS + OGG conversion + Discord voice message post happen in a background task.
#[instrument(skip(state), name = "http.transcribe")]
pub async fn transcribe(
    State(state): State<AppState>,
    Path(_guild_id): Path<String>,
    Json(body): Json<TranscribeRequest>,
) -> Result<(StatusCode, Json<TranscribeResponse>), AppErrorResponse> {
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features are not enabled".to_owned(),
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
    let channel_id = body.channel_id.clone().unwrap_or_else(|| "unknown".to_owned());

    // Download audio from Discord CDN
    let audio_bytes = Client::new()
        .get(&body.audio_url)
        .send()
        .await?
        .bytes()
        .await?;

    if audio_bytes.is_empty() {
        return Err(AppErrorResponse(AppError::Validation(
            "Downloaded audio file is empty".to_owned(),
        )));
    }

    info!(bytes = audio_bytes.len(), mime = %body.mime_type, "transcribing audio");

    // Transcribe + translate (single Gemini multimodal call)
    let extra_langs: Vec<String> = body.extra_langs.iter().map(|l| l.to_lowercase()).collect();
    let tx = call_gemini_transcribe(
        &gemini_key,
        &state.config.translation_model,
        &BASE64.encode(&audio_bytes),
        &body.mime_type,
        &lang_a,
        &lang_b,
        &extra_langs,
    )
    .await
    .map_err(AppErrorResponse)?;

    info!(
        transcript = %tx.transcript,
        source = %tx.source_lang,
        target = %tx.target_lang,
        "transcription complete — spawning TTS task"
    );

    // Spawn TTS + post-to-Discord as background task (non-blocking)
    let bot_token = state.config.discord_bot_token.expose_secret().to_owned();
    let translated_for_tts = tx.translated.clone();
    let target_lang_for_tts = tx.target_lang.clone();
    let channel_id_for_tts = channel_id.clone();
    let message_id_for_tts = body.message_id.clone();

    tokio::spawn(async move {
        match tts_and_post(
            &gemini_key,
            &bot_token,
            &translated_for_tts,
            &target_lang_for_tts,
            &channel_id_for_tts,
            message_id_for_tts.as_deref(),
        )
        .await
        {
            Ok(_) => info!(channel = %channel_id_for_tts, "TTS voice message posted"),
            Err(e) => warn!(error = %e, "TTS background task failed"),
        }
    });

    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let transcript = tx.transcript.clone();
        let translated = tx.translated.clone();
        let source_lang = tx.source_lang.clone();
        let sender_user_id = body.user_id.clone();
        let sender_display_name = body.username.clone().unwrap_or_default();

        tokio::spawn(async move {
            if let Err(e) = push_history(&pool, &channel_id, &transcript, &translated).await {
                warn!(error = %e, "failed to save transcription history");
            }
            if let Some(uid) = sender_user_id {
                if let Err(e) = update_speaker(&pool, &channel_id, &uid, &sender_display_name, &source_lang).await {
                    warn!(error = %e, "failed to update speaker from audio");
                }
            }
        });
    }

    // Return text immediately — Python cog sends the embed without waiting for audio
    Ok((
        StatusCode::OK,
        Json(TranscribeResponse {
            transcript: tx.transcript,
            translated: tx.translated,
            source_lang: tx.source_lang,
            target_lang: tx.target_lang,
        }),
    ))
}

// ── Background TTS pipeline ───────────────────────────────────────────────────

async fn tts_and_post(
    gemini_key: &str,
    bot_token: &str,
    text: &str,
    target_lang: &str,
    channel_id: &str,
    reply_to_message_id: Option<&str>,
) -> Result<(), AppError> {
    let pcm = call_gemini_tts(gemini_key, text, target_lang).await?;
    let (ogg, waveform, duration) = pcm_to_ogg_opus(&pcm, 24_000).await?;
    post_voice_message(bot_token, channel_id, reply_to_message_id, ogg, waveform, duration).await
}

/// Posts a native Discord voice message (IS_VOICE_MESSAGE flag) to a channel.
async fn post_voice_message(
    bot_token: &str,
    channel_id: &str,
    reply_to_message_id: Option<&str>,
    ogg: Vec<u8>,
    waveform: Vec<u8>,
    duration: f32,
) -> Result<(), AppError> {
    let mut payload = json!({
        "flags": 8192,
        "attachments": [{
            "id": 0,
            "filename": "voice-message.ogg",
            "duration_secs": (duration * 100.0).round() / 100.0,
            "waveform": BASE64.encode(&waveform),
        }]
    });

    // Reply to the original voice message so the audio stays anchored even if it arrives late
    if let Some(msg_id) = reply_to_message_id {
        payload["message_reference"] = json!({
            "message_id": msg_id,
            "channel_id": channel_id,
            "fail_if_not_exists": false,
        });
    }

    let part = reqwest::multipart::Part::bytes(ogg)
        .file_name("voice-message.ogg")
        .mime_str("audio/ogg")
        .map_err(|e| AppError::Discord(format!("MIME error: {e}")))?;

    let form = reqwest::multipart::Form::new()
        .text("payload_json", payload.to_string())
        .part("files[0]", part);

    let resp = Client::new()
        .post(format!("https://discord.com/api/v10/channels/{channel_id}/messages"))
        .header("Authorization", format!("Bot {bot_token}"))
        .multipart(form)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("Discord voice post {status}: {body}")));
    }

    Ok(())
}

// ── Gemini calls ──────────────────────────────────────────────────────────────

fn lang_full_name(code: &str) -> &str {
    match code {
        "es" => "Venezuelan Spanish",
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

fn slang_context(lang_a: &str, lang_b: &str) -> &'static str {
    let pair = (lang_a.min(lang_b), lang_a.max(lang_b));
    match pair {
        ("es", "ja") => "Venezuelan Spanish slang and Kansai Japanese dialect are common in this channel. Translate slang to natural equivalents, not literally.",
        ("es", "ru") => "Venezuelan Spanish slang and Russian colloquialisms are common in this channel. Translate slang to natural equivalents, not literally.",
        _ => "Translate slang and colloquialisms to natural equivalents, not literally.",
    }
}

async fn call_gemini_transcribe(
    api_key: &str,
    model: &str,
    audio_b64: &str,
    mime_type: &str,
    lang_a: &str,
    lang_b: &str,
    extra_langs: &[String],
) -> Result<GeminiTranscribeResponse, AppError> {
    let name_a = lang_full_name(lang_a);
    let name_b = lang_full_name(lang_b);
    let slang = slang_context(lang_a, lang_b);

    let mut lang_list = format!("'{lang_a}' ({name_a}) or '{lang_b}' ({name_b})");
    for extra in extra_langs {
        let extra_name = lang_full_name(extra);
        lang_list.push_str(&format!(" or '{extra}' ({extra_name})"));
    }

    let mut direction = format!(
        "If {name_a} → translate to {name_b}. If {name_b} → translate to {name_a}."
    );
    for extra in extra_langs {
        let extra_name = lang_full_name(extra);
        direction.push_str(&format!(" If {extra_name} → translate to {name_a}."));
    }

    let mut valid_codes = format!("\"{lang_a}\" or \"{lang_b}\"");
    for extra in extra_langs {
        valid_codes.push_str(&format!(" or \"{extra}\""));
    }

    let prompt = format!(
        "You are processing a Discord voice message in a language exchange channel.\n\
         \n\
         Tasks:\n\
         1. Transcribe the speech in the audio exactly as spoken.\n\
         2. Detect the language: {lang_list}.\n\
         3. Translate to the other language using natural, colloquial tone. {direction}\n\
         \n\
         {slang}\n\
         \n\
         Respond ONLY with a JSON object, no markdown:\n\
         {{\"transcript\":\"...\",\"source_lang\":{valid_codes},\"target_lang\":{valid_codes},\"translated\":\"...\"}}"
    );

    let payload = json!({
        "contents": [{
            "parts": [
                {"text": prompt},
                {"inlineData": {"mimeType": mime_type, "data": audio_b64}}
            ]
        }],
        "generationConfig": {
            "temperature": 0.1,
            "maxOutputTokens": 500,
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
        return Err(AppError::Discord(format!("Gemini transcribe {status}: {body}")));
    }

    let raw: Value = resp.json().await?;
    let content = raw["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .ok_or_else(|| AppError::Discord("Empty Gemini transcribe response".to_owned()))?;

    serde_json::from_str(content.trim())
        .map_err(|e| AppError::Discord(format!("Parse error: {e}\nRaw: {content}")))
}

/// Returns raw PCM bytes (24 kHz, 16-bit, mono, little-endian).
async fn call_gemini_tts(api_key: &str, text: &str, target_lang: &str) -> Result<Vec<u8>, AppError> {
    let payload = json!({
        "contents": [{"parts": [{"text": text}]}],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {
                "voiceConfig": {
                    "prebuiltVoiceConfig": {"voiceName": tts_voice_for_lang(target_lang)}
                }
            }
        }
    });

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        TTS_MODEL, api_key
    );

    let resp = Client::new().post(&url).json(&payload).send().await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("Gemini TTS {status}: {body}")));
    }

    let raw: Value = resp.json().await?;
    let pcm_b64 = raw["candidates"][0]["content"]["parts"][0]["inlineData"]["data"]
        .as_str()
        .ok_or_else(|| AppError::Discord("Empty TTS response".to_owned()))?;

    BASE64.decode(pcm_b64)
        .map_err(|e| AppError::Discord(format!("TTS decode error: {e}")))
}

// ── Audio processing ──────────────────────────────────────────────────────────

/// Converts raw PCM → OGG/Opus via ffmpeg.
/// Returns (ogg_bytes, waveform_256_bytes, duration_secs).
async fn pcm_to_ogg_opus(pcm: &[u8], sample_rate: u32) -> Result<(Vec<u8>, Vec<u8>, f32), AppError> {
    let mut child = tokio::process::Command::new("ffmpeg")
        .args([
            "-f", "s16le",
            "-ar", &sample_rate.to_string(),
            "-ac", "1",
            "-i", "pipe:0",
            "-c:a", "libopus",
            "-b:a", "64k",
            "-vbr", "on",
            "-f", "ogg",
            "pipe:1",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| AppError::Discord(format!("ffmpeg spawn failed: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(pcm).await
            .map_err(|e| AppError::Discord(format!("ffmpeg stdin error: {e}")))?;
    }

    let out = child.wait_with_output().await
        .map_err(|e| AppError::Discord(format!("ffmpeg wait error: {e}")))?;

    if !out.status.success() {
        return Err(AppError::Discord("ffmpeg OGG conversion failed".to_owned()));
    }

    let waveform = compute_waveform(pcm, WAVEFORM_SAMPLES);
    let duration = pcm.len() as f32 / (sample_rate as f32 * 2.0);

    Ok((out.stdout, waveform, duration))
}

/// Downsamples PCM amplitude to `n` bytes (0–255) for Discord's waveform field.
fn compute_waveform(pcm: &[u8], n: usize) -> Vec<u8> {
    let total = pcm.len() / 2;
    if total == 0 {
        return vec![0u8; n];
    }
    let chunk = (total / n).max(1);
    (0..n)
        .map(|i| {
            let start = (i * chunk * 2).min(pcm.len());
            let end = ((i + 1) * chunk * 2).min(pcm.len());
            let peak = pcm[start..end]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
                .max()
                .unwrap_or(0);
            (peak as f32 / i16::MAX as f32 * 255.0) as u8
        })
        .collect()
}

fn tts_voice_for_lang(lang: &str) -> &'static str {
    match lang {
        "ja" => "Gacrux",
        "ru" | "ky" => "Charon",
        _ => "Algenib",
    }
}

#[derive(Debug, Deserialize)]
struct GeminiTranscribeResponse {
    transcript: String,
    source_lang: String,
    target_lang: String,
    translated: String,
}

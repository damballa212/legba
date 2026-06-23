use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tracing::{info, instrument, warn};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{
            get_history, get_speakers, prompt::build_messages, push_history, update_speaker,
        },
    },
    interfaces::http::{ai::AppErrorResponse, translate},
};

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

#[derive(Debug, Serialize)]
pub struct TranscribeResponse {
    pub transcript: String,
    pub translated: String,
    pub source_lang: String,
    pub target_lang: String,
}

/// POST /guilds/{guild_id}/transcribe
///
/// Downloads audio, transcribes with Whisper, translates with existing pipeline.
/// TTS + Discord voice message post happen in a background task.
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

    let api_key = state
        .config
        .translation_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .ok_or_else(|| AppError::Config("No API key configured for transcription".to_owned()))?
        .expose_secret()
        .to_owned();

    let lang_a = body.lang_a.to_lowercase();
    let lang_b = body.lang_b.to_lowercase();
    let extra_langs: Vec<String> = body.extra_langs.iter().map(|l| l.to_lowercase()).collect();
    let channel_id = body
        .channel_id
        .clone()
        .unwrap_or_else(|| "unknown".to_owned());

    // 1. Download audio from Discord CDN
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

    // 2. Look up speaker info BEFORE Whisper so we can pass a language hint
    let (history, speakers) = if let Some(pool) = state.db.as_ref() {
        let h = get_history(pool, &channel_id).await.unwrap_or_default();
        let s = get_speakers(pool, &channel_id).await.unwrap_or_default();
        (h, s)
    } else {
        (vec![], vec![])
    };

    let lang_hint = body
        .user_id
        .as_deref()
        .and_then(|uid| speakers.iter().find(|s| s.user_id == uid))
        .map(|s| s.lang.as_str());

    // 3. Transcribe with Whisper
    let transcript = call_whisper(
        &api_key,
        &state.config.translation_base_url,
        &audio_bytes,
        &body.mime_type,
        lang_hint,
    )
    .await
    .map_err(AppErrorResponse)?;

    if transcript.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Whisper returned empty transcription".to_owned(),
        )));
    }

    info!(transcript = %transcript, lang_hint = ?lang_hint, "whisper transcription complete");

    // 4. Translate using existing pipeline

    let messages = build_messages(
        &transcript,
        &lang_a,
        &lang_b,
        &extra_langs,
        &history,
        &speakers,
        body.user_id.as_deref(),
        body.username.as_deref(),
    );

    let fallback_api_key = state
        .config
        .translation_fallback_api_key
        .as_ref()
        .or(state.config.openai_api_key.as_ref())
        .map(|k| k.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());

    let fallback2_api_key = state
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
        .map(|m| translate::ModelSlot {
            model: m,
            base_url: &state.config.translation_fallback2_base_url,
            api_key: &fallback2_api_key,
        });

    let (translated_raw, model_used) = translate::call_with_fallback(
        &state.config.translation_model,
        state.config.translation_fallback_model.as_deref(),
        &state.config.translation_base_url,
        &api_key,
        &state.config.translation_fallback_base_url,
        &fallback_api_key,
        fallback2.as_ref(),
        &messages,
    )
    .await
    .map_err(AppErrorResponse)?;

    let (translated, source_lang, target_lang) =
        translate::parse_translation_response(&translated_raw, &transcript, &lang_a, &lang_b);

    if translated.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Translation returned empty response".to_owned(),
        )));
    }

    info!(
        source = %source_lang,
        target = %target_lang,
        model = %model_used,
        "transcription+translation complete — spawning TTS task"
    );

    // 5. Background: TTS + post to Discord
    let bot_token = state.config.discord_bot_token.expose_secret().to_owned();
    let tts_api_key = api_key.clone();
    let tts_base_url = state.config.translation_base_url.clone();
    let translated_for_tts = translated.clone();
    let target_lang_for_tts = target_lang.clone();
    let channel_id_for_tts = channel_id.clone();
    let message_id_for_tts = body.message_id.clone();

    tokio::spawn(async move {
        match tts_and_post(
            &tts_api_key,
            &tts_base_url,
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

    // 6. Persist history
    if let Some(pool) = state.db.as_ref() {
        let pool = pool.clone();
        let transcript_clone = transcript.clone();
        let translated_clone = translated.clone();
        let source_lang_clone = source_lang.clone();
        let sender_user_id = body.user_id.clone();
        let sender_display_name = body.username.clone().unwrap_or_default();

        tokio::spawn(async move {
            if let Err(e) =
                push_history(&pool, &channel_id, &transcript_clone, &translated_clone).await
            {
                warn!(error = %e, "failed to save transcription history");
            }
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
                    warn!(error = %e, "failed to update speaker from audio");
                }
            }
        });
    }

    Ok((
        StatusCode::OK,
        Json(TranscribeResponse {
            transcript,
            translated,
            source_lang,
            target_lang,
        }),
    ))
}

// ── Whisper transcription ────────────────────────────────────────────────────

/// Transcribes audio using OpenAI Whisper.
/// `lang_hint` is an ISO-639-1 code (e.g. "es", "ja") that constrains
/// Whisper's language detection — prevents hallucinations on short clips.
pub(crate) async fn call_whisper(
    api_key: &str,
    base_url: &str,
    audio: &[u8],
    mime_type: &str,
    lang_hint: Option<&str>,
) -> Result<String, AppError> {
    let ext = match mime_type {
        "audio/ogg" => "ogg",
        "audio/webm" => "webm",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mp3" | "audio/mpeg" => "mp3",
        "audio/flac" => "flac",
        "audio/mp4" | "audio/m4a" => "m4a",
        _ => "ogg",
    };

    let part = reqwest::multipart::Part::bytes(audio.to_vec())
        .file_name(format!("audio.{ext}"))
        .mime_str(mime_type)
        .map_err(|e| AppError::Discord(format!("MIME error: {e}")))?;

    let mut form = reqwest::multipart::Form::new()
        .text("model", "whisper-1")
        .text("response_format", "text")
        .part("file", part);

    if let Some(lang) = lang_hint {
        form = form.text("language", lang.to_owned());
    }

    let url = format!("{}/audio/transcriptions", base_url.trim_end_matches('/'));

    let resp = Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Discord(e.to_string()))?
        .post(&url)
        .bearer_auth(api_key)
        .multipart(form)
        .send()
        .await
        .map_err(|e| AppError::Discord(format!("Whisper request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("Whisper API {status}: {body}")));
    }

    Ok(resp.text().await?.trim().to_owned())
}

// ── Background TTS pipeline ─────────────────────────────────────────────────

async fn tts_and_post(
    api_key: &str,
    base_url: &str,
    bot_token: &str,
    text: &str,
    target_lang: &str,
    channel_id: &str,
    reply_to_message_id: Option<&str>,
) -> Result<(), AppError> {
    let (ogg, waveform, duration) = text_to_ogg_voice(api_key, base_url, text, target_lang).await?;
    post_voice_message(
        bot_token,
        channel_id,
        reply_to_message_id,
        ogg,
        waveform,
        duration,
    )
    .await
}

pub(crate) async fn text_to_ogg_voice(
    api_key: &str,
    base_url: &str,
    text: &str,
    target_lang: &str,
) -> Result<(Vec<u8>, Vec<u8>, f32), AppError> {
    let pcm = call_openai_tts(api_key, base_url, text, target_lang).await?;
    pcm_to_ogg_opus(&pcm, 24_000).await
}

/// Calls OpenAI TTS API and returns raw PCM (24 kHz, 16-bit, mono, LE).
async fn call_openai_tts(
    api_key: &str,
    base_url: &str,
    text: &str,
    target_lang: &str,
) -> Result<Vec<u8>, AppError> {
    let payload = json!({
        "model": "tts-1",
        "input": text,
        "voice": tts_voice_for_lang(target_lang),
        "response_format": "pcm",
    });

    let url = format!("{}/audio/speech", base_url.trim_end_matches('/'));

    let resp = Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Discord(e.to_string()))?
        .post(&url)
        .bearer_auth(api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Discord(format!("OpenAI TTS request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!("OpenAI TTS {status}: {body}")));
    }

    Ok(resp.bytes().await?.to_vec())
}

fn tts_voice_for_lang(lang: &str) -> &'static str {
    match lang {
        "ja" => "nova",
        "ru" | "ky" => "onyx",
        _ => "alloy",
    }
}

// ── Discord voice message posting ───────────────────────────────────────────

async fn post_voice_message(
    bot_token: &str,
    channel_id: &str,
    reply_to_message_id: Option<&str>,
    ogg: Vec<u8>,
    waveform: Vec<u8>,
    duration: f32,
) -> Result<(), AppError> {
    use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

    let mut payload = json!({
        "flags": 8192,
        "attachments": [{
            "id": 0,
            "filename": "voice-message.ogg",
            "duration_secs": (duration * 100.0).round() / 100.0,
            "waveform": BASE64.encode(&waveform),
        }]
    });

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
        .post(format!(
            "https://discord.com/api/v10/channels/{channel_id}/messages"
        ))
        .header("Authorization", format!("Bot {bot_token}"))
        .multipart(form)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Discord(format!(
            "Discord voice post {status}: {body}"
        )));
    }

    Ok(())
}

// ── Audio processing ────────────────────────────────────────────────────────

/// Converts raw PCM → OGG/Opus via ffmpeg.
/// Returns (ogg_bytes, waveform_256_bytes, duration_secs).
async fn pcm_to_ogg_opus(
    pcm: &[u8],
    sample_rate: u32,
) -> Result<(Vec<u8>, Vec<u8>, f32), AppError> {
    let mut child = tokio::process::Command::new("ffmpeg")
        .args([
            "-f",
            "s16le",
            "-ar",
            &sample_rate.to_string(),
            "-ac",
            "1",
            "-i",
            "pipe:0",
            "-c:a",
            "libopus",
            "-b:a",
            "64k",
            "-vbr",
            "on",
            "-f",
            "ogg",
            "pipe:1",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| AppError::Discord(format!("ffmpeg spawn failed: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(pcm)
            .await
            .map_err(|e| AppError::Discord(format!("ffmpeg stdin error: {e}")))?;
    }

    let out = child
        .wait_with_output()
        .await
        .map_err(|e| AppError::Discord(format!("ffmpeg wait error: {e}")))?;

    if !out.status.success() {
        return Err(AppError::Discord("ffmpeg OGG conversion failed".to_owned()));
    }

    let waveform = compute_waveform(pcm, WAVEFORM_SAMPLES);
    let duration = pcm.len() as f32 / (sample_rate as f32 * 2.0);

    Ok((out.stdout, waveform, duration))
}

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

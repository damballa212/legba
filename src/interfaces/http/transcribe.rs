use crate::core::audio;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::{info, instrument, warn};

use crate::{
    app::AppState,
    core::{
        errors::AppError,
        translation::{
            TranslationPlatform, TranslationSourceType,
            service::{self, validate_langs},
        },
    },
    interfaces::http::ai::AppErrorResponse,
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
#[instrument(skip(state, body), name = "http.transcribe")]
pub async fn transcribe(
    State(state): State<AppState>,
    Path(guild_id): Path<String>,
    Json(body): Json<TranscribeRequest>,
) -> Result<(StatusCode, Json<TranscribeResponse>), AppErrorResponse> {
    if !state.config.ai_enabled {
        return Err(AppErrorResponse(AppError::Config(
            "AI features are not enabled".to_owned(),
        )));
    }

    let (api_key, base_url, model) = state
        .config
        .whisper_credentials()
        .ok_or_else(|| AppError::Config("No API key configured for transcription".to_owned()))?;
    let api_key = api_key.expose_secret().to_owned();
    let base_url = base_url.to_owned();
    let model = model.to_owned();

    let (lang_a, lang_b, extra_langs) =
        validate_langs(&body.lang_a, &body.lang_b, &body.extra_langs).map_err(AppErrorResponse)?;

    let channel_id = crate::core::conversation::api(&guild_id, body.channel_id.as_deref());

    let audio_bytes = audio::download_discord(&body.audio_url).await?;

    info!(bytes = audio_bytes.len(), "transcribing audio");

    let transcript = call_whisper(
        &api_key,
        &base_url,
        &model,
        &audio_bytes,
        &body.mime_type,
        None,
    )
    .await
    .map_err(AppErrorResponse)?;

    if transcript.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Whisper returned empty transcription".to_owned(),
        )));
    }

    info!("whisper transcription complete");

    let req = service::TranslationRequest {
        text: transcript.clone(),
        lang_a,
        lang_b,
        extra_langs,
        channel_id: channel_id.clone(),
        user_id: body.user_id.clone(),
        display_name: body.username.clone(),
        message_id: body.message_id.clone(),
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Voice,
        db_context_timeout: None,
    };

    let result = service::translate(&state.config, state.db.as_ref(), &req)
        .await
        .map_err(AppErrorResponse)?;

    if result.translated.is_empty() {
        return Err(AppErrorResponse(AppError::Discord(
            "Translation returned empty response".to_owned(),
        )));
    }

    info!(
        source = %result.source_lang,
        target = %result.target_lang,
        model = %result.model_used,
        "transcription+translation complete"
    );

    if let Some(destination) = body.channel_id.filter(|s| valid_id(s))
        && valid_id(&guild_id)
        && let Some((key, url, model)) = state.config.tts_credentials()
    {
        let credentials = (
            key.expose_secret().to_owned(),
            url.to_owned(),
            model.to_owned(),
        );
        let text = result.translated.clone();
        let lang = result.target_lang.clone();
        tokio::spawn(async move {
            let Ok(channels) = state.discord.get_channels(&guild_id).await else {
                return;
            };
            if !channels.iter().any(|c| c.id == destination) {
                return;
            }
            if tts_and_post(
                (&credentials.0, &credentials.1, &credentials.2),
                state.config.discord_bot_token.expose_secret(),
                &text,
                &lang,
                &destination,
                body.message_id.as_deref(),
            )
            .await
            .is_err()
            {
                warn!("TTS background task failed");
            }
        });
    }

    Ok((
        StatusCode::OK,
        Json(TranscribeResponse {
            transcript,
            translated: result.translated,
            source_lang: result.source_lang,
            target_lang: result.target_lang,
        }),
    ))
}

// ── Whisper transcription ────────────────────────────────────────────────────

fn valid_id(id: &str) -> bool {
    id.parse::<u64>()
        .is_ok_and(|n| n != 0 && n.to_string() == id)
}

pub(crate) async fn call_whisper(
    api_key: &str,
    base_url: &str,
    model: &str,
    audio: &[u8],
    mime_type: &str,
    lang_hint: Option<&str>,
) -> Result<String, AppError> {
    let wav = audio::speech_input(audio, mime_type).await?;
    let part = reqwest::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")?;

    let mut form = reqwest::multipart::Form::new()
        .text("model", model.to_owned())
        .text("response_format", "text")
        .part("file", part);

    if let Some(lang) = lang_hint {
        form = form.text("language", lang.to_owned());
    }

    let url = format!("{}/audio/transcriptions", base_url.trim_end_matches('/'));

    let resp = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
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
        return Err(AppError::Discord(format!("Whisper API {status}")));
    }

    let bytes = audio::read_bounded(resp, 128 * 1024).await?;
    std::str::from_utf8(&bytes)
        .map(|t| t.trim().to_owned())
        .map_err(|_| AppError::Discord("Invalid transcript".to_owned()))
}

// ── Background TTS pipeline ─────────────────────────────────────────────────

pub(crate) async fn tts_and_post(
    credentials: (&str, &str, &str),
    bot_token: &str,
    text: &str,
    target_lang: &str,
    channel_id: &str,
    reply_to_message_id: Option<&str>,
) -> Result<(), AppError> {
    let (ogg, waveform, duration) = text_to_ogg_voice(credentials, text, target_lang).await?;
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
    credentials: (&str, &str, &str),
    text: &str,
    target_lang: &str,
) -> Result<(Vec<u8>, Vec<u8>, f32), AppError> {
    let pcm = call_openai_tts(credentials, text, target_lang).await?;
    pcm_to_ogg_opus(&pcm, 24_000).await
}

async fn call_openai_tts(
    (api_key, base_url, model): (&str, &str, &str),
    text: &str,
    target_lang: &str,
) -> Result<Vec<u8>, AppError> {
    let payload = json!({
        "model": model,
        "input": text,
        "voice": tts_voice_for_lang(target_lang),
        "response_format": "pcm",
    });

    let url = format!("{}/audio/speech", base_url.trim_end_matches('/'));

    let resp = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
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
        return Err(AppError::Discord(format!("OpenAI TTS {status}")));
    }

    audio::read_bounded(resp, audio::MAX_BYTES).await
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

    let resp = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()?
        .post(format!(
            "https://discord.com/api/v10/channels/{channel_id}/messages"
        ))
        .header("Authorization", format!("Bot {bot_token}"))
        .multipart(form)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        return Err(AppError::Discord(format!("Discord voice post {status}")));
    }

    Ok(())
}

// ── Audio processing ────────────────────────────────────────────────────────

async fn pcm_to_ogg_opus(
    pcm: &[u8],
    sample_rate: u32,
) -> Result<(Vec<u8>, Vec<u8>, f32), AppError> {
    let ogg = audio::convert(
        pcm,
        &[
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
        ],
        audio::MAX_BYTES,
    )
    .await?;
    let waveform = compute_waveform(pcm, WAVEFORM_SAMPLES);
    let duration = pcm.len() as f32 / (sample_rate as f32 * 2.0);

    Ok((ogg, waveform, duration))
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
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b).unsigned_abs())
                .max()
                .unwrap_or(0);
            (peak as f32 / i16::MAX as f32 * 255.0) as u8
        })
        .collect()
}

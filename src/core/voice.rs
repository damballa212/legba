//! Shared transcription, translation and optional speech synthesis.
use crate::core::{
    audio,
    config::AppConfig,
    errors::{AppError, AppResult},
    translation::{TranslationRequest, TranslationResult, TranslationSourceType, service},
    transport::client,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::json;
use sqlx::PgPool;

const WAVEFORM_SAMPLES: usize = 256;

pub(crate) enum AudioInput<'a> {
    DiscordAttachment(&'a str),
    Recording(Vec<u8>),
    LiveBase64(&'a str),
}

pub(crate) async fn transcribe_and_translate(
    config: &AppConfig,
    db: Option<&PgPool>,
    input: AudioInput<'_>,
    mime_type: &str,
    request: impl FnOnce(String, TranslationSourceType) -> TranslationRequest,
) -> AppResult<(String, TranslationResult)> {
    let (transcript, source) = transcribe_input(config, input, mime_type).await?;
    let req = request(transcript, source);
    let result = service::translate(config, db, &req).await?;
    if result.translated.trim().is_empty() {
        return Err(AppError::Discord(
            "Translation returned empty response".into(),
        ));
    }
    Ok((req.text, result))
}

/// Keep audio failures distinct from translation failures so a caption can
/// still be translated without replaying a request to the text provider.
pub(crate) async fn transcribe_input(
    config: &AppConfig,
    input: AudioInput<'_>,
    mime_type: &str,
) -> AppResult<(String, TranslationSourceType)> {
    if !config.ai_enabled {
        return Err(AppError::Config("AI features are not enabled".into()));
    }
    if matches!(&input, AudioInput::LiveBase64("")) {
        return Err(AppError::Validation("audio_b64 is empty".into()));
    }
    if matches!(&input, AudioInput::LiveBase64(data) if data.len() > audio::MAX_BASE64_BYTES) {
        return Err(AppError::Validation("Audio exceeds 10 MiB".into()));
    }
    let (key, url, model) = config
        .whisper_credentials()
        .ok_or_else(|| AppError::Config("No API key configured for transcription".into()))?;
    let (bytes, source) = match input {
        AudioInput::DiscordAttachment(url) => (
            audio::download_discord(url).await?,
            TranslationSourceType::Voice,
        ),
        AudioInput::Recording(bytes) => (bytes, TranslationSourceType::Voice),
        AudioInput::LiveBase64(data) => (
            BASE64
                .decode(data)
                .map_err(|_| AppError::Validation("Invalid base64 audio".into()))?,
            TranslationSourceType::LiveVoice,
        ),
    };
    let transcript = call_whisper(key.expose_secret(), url, model, &bytes, mime_type).await?;
    if transcript.is_empty() {
        return Err(if source == TranslationSourceType::LiveVoice {
            AppError::Validation("Empty transcription result".into())
        } else {
            AppError::Discord("Whisper returned empty transcription".into())
        });
    }
    Ok((transcript, source))
}

async fn call_whisper(
    api_key: &str,
    base_url: &str,
    model: &str,
    audio: &[u8],
    mime_type: &str,
) -> Result<String, AppError> {
    let wav = audio::speech_input(audio, mime_type).await?;
    let part = reqwest::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")?;

    let json_transcript = model == "gpt-transcribe" || model.starts_with("gpt-transcribe-");
    let mut form = reqwest::multipart::Form::new()
        .text("model", model.to_owned())
        .part("file", part);
    if !json_transcript {
        form = form.text("response_format", "text");
    }

    let url = format!("{}/audio/transcriptions", base_url.trim_end_matches('/'));

    let resp = client()
        .post(&url)
        .bearer_auth(api_key)
        .multipart(form)
        .send()
        .await
        .map_err(|e| AppError::Discord(format!("Whisper request failed: {}", e.without_url())))?;

    if !resp.status().is_success() {
        let status = resp.status();
        return Err(AppError::Discord(format!("Whisper API {status}")));
    }

    let bytes = audio::read_bounded(resp, 128 * 1024).await?;
    if json_transcript {
        #[derive(serde::Deserialize)]
        struct Transcript {
            text: String,
        }
        return serde_json::from_slice::<Transcript>(&bytes)
            .map(|t| t.text.trim().to_owned())
            .map_err(|_| AppError::Discord("Invalid transcript".into()));
    }
    std::str::from_utf8(&bytes)
        .map(|t| t.trim().to_owned())
        .map_err(|_| AppError::Discord("Invalid transcript".to_owned()))
}

// ── Background TTS pipeline ─────────────────────────────────────────────────

pub(crate) async fn post_discord_reply(
    config: &AppConfig,
    result: &TranslationResult,
    channel_id: &str,
    reply_to_message_id: Option<&str>,
) -> AppResult<()> {
    let Some(token) = config.discord_bot_token.as_ref() else {
        return Ok(());
    };
    let (ogg, waveform, duration) = translated_voice(config, result).await?;
    post_voice_message(
        token.expose_secret(),
        channel_id,
        reply_to_message_id,
        ogg,
        waveform,
        duration,
    )
    .await
}

pub(crate) async fn translated_voice(
    config: &AppConfig,
    result: &TranslationResult,
) -> AppResult<(Vec<u8>, Vec<u8>, f32)> {
    let (key, url, model) = config
        .tts_credentials()
        .ok_or_else(|| AppError::Config("TTS unavailable".into()))?;
    let pcm = call_openai_tts(
        (key.expose_secret(), url, model),
        &result.translated,
        config.tts_voice_for(&result.target_lang),
    )
    .await?;
    pcm_to_ogg_opus(&pcm, 24_000).await
}

async fn call_openai_tts(
    (api_key, base_url, model): (&str, &str, &str),
    text: &str,
    voice: &str,
) -> Result<Vec<u8>, AppError> {
    let payload = json!({
        "model": model,
        "input": text,
        "voice": voice,
        "response_format": "pcm",
    });

    let url = format!("{}/audio/speech", base_url.trim_end_matches('/'));

    let resp = client()
        .post(&url)
        .bearer_auth(api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            AppError::Discord(format!("OpenAI TTS request failed: {}", e.without_url()))
        })?;

    if !resp.status().is_success() {
        let status = resp.status();
        return Err(AppError::Discord(format!("OpenAI TTS {status}")));
    }

    audio::read_bounded(resp, audio::MAX_BYTES).await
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

    let resp = client()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{conversation, translation::TranslationPlatform};
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, method, path},
    };

    async fn provider(translations: u64) -> (MockServer, AppConfig) {
        let server = MockServer::start().await;
        let url = server.uri();
        let config = AppConfig::from_pairs([
            ("DATABASE_URL", "postgres://localhost/unused"),
            ("AI_ENABLED", "true"),
            ("TRANSLATION_API_KEY", "mock"),
            ("TRANSLATION_BASE_URL", url.as_str()),
            ("WHISPER_BASE_URL", url.as_str()),
            ("TTS_BASE_URL", url.as_str()),
        ])
        .unwrap();
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "choices": [{"message": {"content": r#"{"translated":"Привет, как дела?","source_lang":"es"}"#}}]
            })))
            .expect(translations)
            .mount(&server)
            .await;
        (server, config)
    }

    fn request(text: String, source_type: TranslationSourceType) -> TranslationRequest {
        TranslationRequest {
            text,
            lang_a: "es".into(),
            lang_b: "ru".into(),
            extra_langs: vec![],
            channel_id: conversation::api("12", Some("34")),
            user_id: Some("56".into()),
            display_name: None,
            message_id: None,
            platform: TranslationPlatform::Api,
            source_type,
            db_context_timeout: None,
        }
    }

    #[tokio::test]
    async fn text_only_contacts_the_translation_endpoint() {
        let (server, config) = provider(1).await;
        let req = request("Hola, ¿cómo estás?".into(), TranslationSourceType::Text);
        let result = service::translate(&config, None, &req).await.unwrap();
        assert_eq!(result.translated, "Привет, как дела?");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn file_transcription_uses_only_the_text_from_gpt_transcribe() {
        let (server, mut config) = provider(0).await;
        config.whisper_model = "gpt-transcribe".into();
        Mock::given(method("POST"))
            .and(path("/audio/transcriptions"))
            .and(|req: &wiremock::Request| {
                let body = String::from_utf8_lossy(&req.body);
                body.contains("gpt-transcribe") && !body.contains("response_format")
            })
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "text":" Hola. ", "languages":[{"code":"es"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let (audio, _, _) = pcm_to_ogg_opus(&[0; 12000], 24000).await.unwrap();
        let (text, _) = transcribe_input(&config, AudioInput::Recording(audio), "audio/ogg")
            .await
            .unwrap();
        assert_eq!(text, "Hola.");
    }

    #[tokio::test]
    async fn synthetic_voice_round_trip_and_live_chunk() {
        let (server, config) = provider(2).await;
        Mock::given(method("POST"))
            .and(path("/audio/transcriptions"))
            .and(|req: &wiremock::Request| req.body.windows(4).any(|w| w == b"RIFF"))
            .respond_with(ResponseTemplate::new(200).set_body_string(" Hola, ¿cómo estás?\n"))
            .expect(2)
            .mount(&server)
            .await;
        let pcm = vec![0u8; 12000];
        Mock::given(method("POST"))
            .and(path("/audio/speech"))
            .and(body_partial_json(
                json!({"input": "Привет, как дела?", "voice": "onyx", "response_format":"pcm"}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(pcm.clone()))
            .expect(1)
            .mount(&server)
            .await;
        let (clip, _, _) = pcm_to_ogg_opus(&pcm, 24000).await.unwrap();
        let encoded = BASE64.encode(&clip);
        for (input, expected) in [
            (AudioInput::Recording(clip), TranslationSourceType::Voice),
            (
                AudioInput::LiveBase64(&encoded),
                TranslationSourceType::LiveVoice,
            ),
        ] {
            let (transcript, result) =
                transcribe_and_translate(&config, None, input, "audio/ogg", |text, source| {
                    assert_eq!(source, expected);
                    request(text, source)
                })
                .await
                .unwrap();
            assert_eq!(transcript, "Hola, ¿cómo estás?");
            assert_eq!(result.translated, "Привет, как дела?");
            if expected == TranslationSourceType::Voice {
                let (ogg, waveform, duration) = translated_voice(&config, &result).await.unwrap();
                assert!(ogg.starts_with(b"OggS"));
                assert_eq!(waveform.len(), WAVEFORM_SAMPLES);
                assert_eq!(duration, 0.25);
            }
        }
    }
}

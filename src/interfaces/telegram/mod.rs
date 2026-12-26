mod commands;
#[cfg(test)]
mod regression;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

const TELEGRAM_DB_CONTEXT_TIMEOUT: Duration = Duration::from_millis(750);

use crate::{
    app::AppState,
    core::{
        chat::{ChatResponse, answer_term, answer_with_search, lang_flag, question_term},
        errors::AppError,
        telegram::{
            InboundTelegramContent, InboundTelegramMessage, TELEGRAM_WEBHOOK_SECRET_HEADER,
            TelegramSendMessageRequest, TelegramUpdate, chat_config, client::TelegramClient,
            extract_inbound_message, format_compact_translation, is_chat_allowed,
            telegram_context_id, verify_webhook_secret,
        },
        translation::{TranslationPlatform, TranslationSourceType, service},
        voice::{self, AudioInput},
    },
    interfaces::http::AppErrorResponse,
};

fn reply(inbound: &InboundTelegramMessage, text: String) -> TelegramSendMessageRequest {
    let mut request =
        TelegramSendMessageRequest::translation_reply(inbound.chat_id, inbound.message_id, text);
    request.message_thread_id = inbound.message_thread_id;
    request
}

async fn deliver(
    claim: &crate::core::delivery::Claim,
    send: impl Future<Output = Result<(), AppError>>,
) -> Result<(), AppError> {
    if !claim.begin_send().await? {
        return Err(AppError::Validation("Delivery claim expired".into()));
    }
    send.await?;
    // Optional speech must not delay the written acknowledgement.
    claim.finish(true).await
}

async fn deliver_voice_reply(
    written: impl Future<Output = Result<(), AppError>>,
    voice: impl Future<Output = Result<(), AppError>>,
) -> Result<(), AppError> {
    written.await?;
    if voice.await.is_err() {
        warn!("Telegram voice unavailable after written reply");
    }
    Ok(())
}

pub async fn telegram_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(update): Json<TelegramUpdate>,
) -> Result<(StatusCode, Json<Value>), AppErrorResponse> {
    let expected_secret = state
        .config
        .telegram_webhook_secret
        .as_ref()
        .ok_or_else(|| {
            AppErrorResponse(AppError::Config(
                "TELEGRAM_WEBHOOK_SECRET is required for Telegram webhook".to_owned(),
            ))
        })?
        .expose_secret()
        .to_owned();

    let header_value = headers
        .get(TELEGRAM_WEBHOOK_SECRET_HEADER)
        .and_then(|value| value.to_str().ok());
    verify_webhook_secret(header_value, &expected_secret).map_err(AppErrorResponse)?;

    let Some(inbound) = extract_inbound_message(&update, state.telegram_bot_username.as_deref())
    else {
        return Ok((StatusCode::OK, Json(json!({ "ok": true, "ignored": true }))));
    };

    if !is_chat_allowed(
        inbound.chat_id,
        &state.config.telegram_allowed_chat_ids,
        state.config.telegram_allow_all_chats,
    ) {
        return Err(AppErrorResponse(AppError::Unauthorized(format!(
            "Telegram chat {} is not allowed",
            inbound.chat_id
        ))));
    }

    if state.config.telegram_bot_token.is_none() {
        return Err(AppErrorResponse(AppError::Config(
            "TELEGRAM_BOT_TOKEN is required".to_owned(),
        )));
    }

    use crate::core::work::Kind;
    let kind = match &inbound.content {
        InboundTelegramContent::Text(_) => Kind::Translation,
        InboundTelegramContent::Voice { .. } => Kind::Voice,
        InboundTelegramContent::Mention(_) => Kind::Mention,
    };
    let job = state.clone();
    if !state.work.submit(
        telegram_context_id(inbound.chat_id),
        inbound.context_id(),
        format!("telegram:{}", inbound.user_id),
        kind,
        async move {
            if process_inbound_message(job, inbound).await.is_err() {
                warn!("Telegram message processing failed");
            }
        },
    ) {
        return Ok((StatusCode::TOO_MANY_REQUESTS, Json(json!({"ok":false}))));
    }

    Ok((StatusCode::OK, Json(json!({ "ok": true }))))
}

async fn process_inbound_message(
    state: AppState,
    inbound: InboundTelegramMessage,
) -> Result<(), AppError> {
    info!(
        chat_id = inbound.chat_id,
        message_id = inbound.message_id,
        update_age_secs = telegram_update_age_secs(inbound.message_date),
        "Telegram update received"
    );

    let token = state
        .config
        .telegram_bot_token
        .as_ref()
        .ok_or_else(|| AppError::Config("TELEGRAM_BOT_TOKEN is required".to_owned()))?
        .expose_secret()
        .to_owned();
    let telegram = TelegramClient::new(token)?;
    process_with_client(state, inbound, telegram).await
}

async fn process_with_client(
    state: AppState,
    mut inbound: InboundTelegramMessage,
    telegram: TelegramClient,
) -> Result<(), AppError> {
    let started_at = Instant::now();
    let defaults = (
        state.config.telegram_default_lang_a.as_str(),
        state.config.telegram_default_lang_b.as_str(),
    );
    let context_id = inbound.context_id();

    if let InboundTelegramContent::Text(text) = &inbound.content
        && let Some(rest) = crate::core::commands::command_body(text)
    {
        let Some(pool) = state.db.as_ref() else {
            return Ok(());
        };
        let Some(claim) =
            crate::core::delivery::claim(pool, &context_id, &inbound.message_id.to_string())
                .await?
        else {
            return Ok(());
        };
        if !claim.begin_send().await? {
            return Ok(());
        }
        let command_reply = match crate::core::preferences::command(
            pool,
            &context_id,
            &inbound.user_id.to_string(),
            state
                .config
                .telegram_admin_user_ids
                .contains(&inbound.user_id),
            state
                .config
                .history_enabled
                .then_some(state.config.retention_days),
            rest.trim(),
        )
        .await
        {
            Some(reply) => reply,
            None => {
                commands::dispatch(
                    state.db.as_ref(),
                    inbound.chat_id,
                    inbound.user_id,
                    &state.config.telegram_admin_user_ids,
                    defaults,
                    rest.trim(),
                )
                .await
            }
        };
        let result = telegram.send_message(reply(&inbound, command_reply)).await;
        claim.finish(result.is_ok()).await?;
        result?;
        return Ok(());
    }

    if !state.config.ai_enabled {
        return Ok(());
    }
    let Some(pool) = state.db.as_ref() else {
        return Ok(());
    };
    let (lang_a, lang_b, search) = if matches!(&inbound.content, InboundTelegramContent::Mention(_))
    {
        let Some(langs) = crate::core::preferences::mention_languages(
            pool,
            &context_id,
            None,
            Some((inbound.chat_id, defaults.0, defaults.1)),
        )
        .await?
        else {
            return Ok(());
        };
        langs
    } else {
        // Normalize only after command and mention dispatch. Captions are data.
        if let InboundTelegramContent::Voice { caption, .. } = &mut inbound.content
            && state.config.whisper_credentials().is_none()
        {
            let Some(text) = caption.take() else {
                return Ok(());
            };
            inbound.content = InboundTelegramContent::Text(text);
        }
        match chat_config::get(pool, inbound.chat_id).await? {
            Some(c) if c.translation_enabled => (c.lang_a, c.lang_b, false),
            Some(_) => return Ok(()),
            None => (defaults.0.into(), defaults.1.into(), false),
        }
    };
    let Some(claim) =
        crate::core::delivery::claim(pool, &context_id, &inbound.message_id.to_string()).await?
    else {
        return Ok(());
    };
    let translate = |text: String, source_type| service::TranslationRequest {
        text,
        lang_a: lang_a.clone(),
        lang_b: lang_b.clone(),
        extra_langs: vec![],
        channel_id: context_id.clone(),
        user_id: Some(inbound.user_id.to_string()),
        display_name: Some(inbound.display_name.clone()),
        message_id: Some(inbound.message_id.to_string()),
        platform: TranslationPlatform::Telegram,
        source_type,
        db_context_timeout: Some(TELEGRAM_DB_CONTEXT_TIMEOUT),
    };
    let processed: Result<(), AppError> = async {
        match &inbound.content {
            InboundTelegramContent::Text(text) => {
                let req = translate(text.clone(), TranslationSourceType::Text);
                let result = service::translate(&state.config, state.db.as_ref(), &req).await?;
                deliver(
                    &claim,
                    telegram.send_message(reply(
                        &inbound,
                        format_compact_translation(&result.target_lang, &result.translated),
                    )),
                )
                .await?;
                info!(
                    chat_id = inbound.chat_id,
                    message_id = inbound.message_id,
                    total_ms = started_at.elapsed().as_millis(),
                    "Telegram text message processed"
                );
            }
            InboundTelegramContent::Voice {
                file_id,
                mime_type,
                caption,
            } => {
                let recording = async {
                    let audio = telegram.download_file_by_id(file_id).await?;
                    voice::transcribe_input(
                        &state.config,
                        AudioInput::Recording(audio),
                        mime_type.as_deref().unwrap_or("audio/ogg"),
                    )
                    .await
                }
                .await;
                let (text, source) = match (recording, caption) {
                    (Ok((transcript, source)), Some(caption)) => {
                        (format!("{caption}\n{transcript}"), source)
                    }
                    (Ok(pair), None) => pair,
                    (Err(_), Some(caption)) => {
                        warn!("Telegram audio unavailable, translating caption only");
                        (caption.clone(), TranslationSourceType::Text)
                    }
                    (Err(error), None) => return Err(error),
                };
                let req = translate(text, source);
                let result = service::translate(&state.config, Some(pool), &req).await?;
                let mut text_reply =
                    format_compact_translation(&result.target_lang, &result.translated);
                if source == TranslationSourceType::Voice {
                    text_reply.push_str(&format!("\n🎙️ {}", req.text));
                }
                deliver_voice_reply(
                    deliver(&claim, telegram.send_message(reply(&inbound, text_reply))),
                    async {
                        if source != TranslationSourceType::Voice
                            || state.config.tts_credentials().is_none()
                        {
                            return Ok(());
                        }
                        let (ogg, _, duration) =
                            voice::translated_voice(&state.config, &result).await?;
                        let duration_secs = duration.ceil().max(1.0) as i64;
                        telegram
                            .send_voice_reply(
                                inbound.chat_id,
                                inbound.message_id,
                                inbound.message_thread_id,
                                ogg,
                                duration_secs,
                            )
                            .await
                    },
                )
                .await?;
                info!(
                    chat_id = inbound.chat_id,
                    message_id = inbound.message_id,
                    total_ms = started_at.elapsed().as_millis(),
                    "Telegram voice message processed"
                );
            }
            InboundTelegramContent::Mention(question) => {
                let response =
                    answer_with_search(&state.config, question, &lang_a, &lang_b, search).await?;
                let text_reply =
                    mention_reply_text(&lang_a, &lang_b, &response, &inbound.display_name);
                deliver(&claim, telegram.send_message(reply(&inbound, text_reply))).await?;
                info!(
                    chat_id = inbound.chat_id,
                    message_id = inbound.message_id,
                    total_ms = started_at.elapsed().as_millis(),
                    "Telegram mention chat processed"
                );
            }
        }

        Ok(())
    }
    .await;
    if processed.is_err() {
        claim.finish(false).await?;
    }
    processed
}

fn mention_reply_text(
    lang_a: &str,
    lang_b: &str,
    response: &ChatResponse,
    display_name: &str,
) -> String {
    let flag_a = lang_flag(lang_a);
    let flag_b = lang_flag(lang_b);
    format!(
        "💬 {} · {}\n{flag_a} {}\n{flag_b} {}\n\n❓ {} · {}\n{flag_a} {}\n{flag_b} {}\n\n🤖 IA · {display_name}",
        answer_term(lang_a),
        answer_term(lang_b),
        response.answer_a,
        response.answer_b,
        question_term(lang_a),
        question_term(lang_b),
        response.question_a,
        response.question_b,
    )
}

fn telegram_update_age_secs(message_date: Option<i64>) -> Option<u64> {
    let message_date = message_date?;
    if message_date < 0 {
        return None;
    }

    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(now.saturating_sub(message_date as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) mod common {
        use crate as legba;
        include!("../../../tests/common/mod.rs");
    }

    #[tokio::test]
    async fn telegram_opt_in_replay_and_disable_with_local_providers() {
        use crate::core::config::AppConfig;
        use InboundTelegramContent::{Mention, Text};
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        Mock::given(path("/botfixture/sendMessage"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok":true,"result":{}})))
            .expect(5)
            .mount(&server)
            .await;
        Mock::given(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"choices":[{"message":{"content":r#"{"es":"hola","en":"hello"}"#}}]}),
            ))
            .expect(1)
            .mount(&server)
            .await;
        let config = AppConfig::from_pairs([
            ("DATABASE_URL", "unused"),
            ("TELEGRAM_ADMIN_USER_IDS", "7"),
            ("TELEGRAM_DEFAULT_LANG_B", "en"),
            ("AI_ENABLED", "true"),
            ("TRANSLATION_BASE_URL", server.uri().as_str()),
            ("TRANSLATION_API_KEY", "fixture"),
        ])
        .unwrap();
        let pool = common::test_pool().await;
        let state = AppState::new(config, pool.clone(), None).unwrap();
        let telegram = TelegramClient::mock(server.uri());
        let chat_id = -(uuid::Uuid::new_v4().as_u128() as i64).saturating_abs();
        for (message_id, content) in [
            (1, Text("!quip help".into())),
            (2, Mention("hello?".into())),
            (3, Text("!quip mentions on".into())),
            (4, Text("!quip assistant on".into())),
            (5, Mention("hello?".into())),
            (5, Mention("hello?".into())),
            (6, Text("!quip translation deactivate".into())),
            (7, Text("hello".into())),
        ] {
            let inbound = InboundTelegramMessage {
                chat_id,
                message_id,
                message_thread_id: Some(if message_id == 7 { 12 } else { 11 }),
                message_date: None,
                user_id: 7,
                display_name: "Demo".into(),
                content,
            };
            process_with_client(state.clone(), inbound, telegram.clone())
                .await
                .unwrap();
        }
        let cfg = chat_config::get(&pool, chat_id).await.unwrap().unwrap();
        assert!(!cfg.translation_enabled);
        assert_eq!(cfg.lang_b, "en");
        let requests = server.received_requests().await.unwrap();
        let replies: Vec<_> = requests
            .iter()
            .filter(|r| r.url.path().ends_with("sendMessage"))
            .map(|r| {
                r.body_json::<Value>().unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert!(replies[0].contains("Quip"));
        assert!(replies[3].contains("hola"));
        assert!(replies[3].find("hello").unwrap() < replies[3].find("❓").unwrap());
        for request in requests
            .iter()
            .filter(|r| r.url.path().ends_with("sendMessage"))
        {
            assert_eq!(
                request.body_json::<Value>().unwrap()["message_thread_id"],
                11
            );
        }
    }
    #[test]
    fn mentions_preserve_unicode_around_repeated_matches() {
        let update: TelegramUpdate = serde_json::from_value(json!({
            "update_id": 1,
            "message": {
                "message_id": 2,
                "from": {"id": 7, "is_bot": false, "first_name": "Demo"},
                "chat": {"id": -42, "type": "group"},
                "text": "İ🙂 @QuipBot 世界 @QUIPBOT 🚀"
            }
        }))
        .unwrap();
        assert_eq!(
            extract_inbound_message(&update, Some("QuipBot"))
                .unwrap()
                .content,
            InboundTelegramContent::Mention("İ🙂  世界  🚀".into())
        );
    }

    #[tokio::test]
    async fn written_reply_precedes_and_survives_tts_failure() {
        use crate::core::{config::AppConfig, translation::TranslationResult};
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

        let server = MockServer::start().await;
        Mock::given(path("/audio/speech"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1)
            .mount(&server)
            .await;
        let config = AppConfig::from_pairs([
            ("DATABASE_URL", "postgres://localhost/unused"),
            ("TTS_BASE_URL", server.uri().as_str()),
            ("TTS_API_KEY", "mock"),
        ])
        .unwrap();
        let translation = TranslationResult {
            translated: "Hello".into(),
            source_lang: "es".into(),
            target_lang: "en".into(),
            model_used: "mock".into(),
            latency_ms: 1,
        };
        let sent = std::cell::Cell::new(false);
        let result = deliver_voice_reply(
            async {
                sent.set(true);
                Ok(())
            },
            async {
                assert!(sent.get());
                voice::translated_voice(&config, &translation)
                    .await
                    .map(|_| ())
            },
        )
        .await;
        assert!(sent.get());
        assert!(result.is_ok());
    }
}

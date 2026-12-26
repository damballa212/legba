use super::{tests::common, *};
use crate::core::{audio, config::AppConfig, translation::get_history};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

fn fixture(chat_id: i64, topic: i64, content: InboundTelegramContent) -> InboundTelegramMessage {
    InboundTelegramMessage {
        chat_id,
        message_thread_id: Some(topic),
        message_id: 77,
        message_date: None,
        user_id: 7,
        display_name: "Demo".into(),
        content,
    }
}

fn config(url: &str, stt: bool, tts: bool) -> AppConfig {
    AppConfig::from_pairs([
        ("DATABASE_URL", "unused"),
        ("TELEGRAM_ADMIN_USER_IDS", "7"),
        ("AI_ENABLED", "true"),
        ("HISTORY_ENABLED", "true"),
        ("TRANSLATION_BASE_URL", url),
        ("TRANSLATION_API_KEY", "fixture"),
        ("WHISPER_BASE_URL", if stt { url } else { "" }),
        ("TTS_BASE_URL", if tts { url } else { "" }),
    ])
    .unwrap()
}

fn success() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"ok":true,"result":{}}))
}

fn translation(text: &str) -> ResponseTemplate {
    let content = json!({"translated":text,"source_lang":"en"}).to_string();
    ResponseTemplate::new(200).set_body_json(json!({"choices":[{"message":{"content":content}}]}))
}

#[tokio::test]
async fn unicode_parts_are_lossless_and_retain_the_reply_address() {
    let server = MockServer::start().await;
    Mock::given(path("/botfixture/sendMessage"))
        .respond_with(success())
        .expect(3)
        .mount(&server)
        .await;
    let inbound = fixture(-42, 8, InboundTelegramContent::Text("hello".into()));
    let text = format!("{}{}終", "a".repeat(4095), "🙂".repeat(2048));
    TelegramClient::mock(server.uri())
        .send_message(reply(&inbound, text.clone()))
        .await
        .unwrap();
    let mut joined = String::new();
    for (request, units) in server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .zip([4095, 4096, 1])
    {
        let body = request.body_json::<Value>().unwrap();
        assert_eq!(body["chat_id"], -42);
        assert_eq!(body["message_thread_id"], 8);
        assert_eq!(body["reply_parameters"]["message_id"], 77);
        let part = body["text"].as_str().unwrap();
        assert_eq!(part.encode_utf16().count(), units);
        joined.push_str(part);
    }
    assert_eq!(joined, text);
}

#[tokio::test]
async fn partial_failure_stops_and_fences_the_entire_reply() {
    let server = MockServer::start().await;
    Mock::given(path("/chat/completions"))
        .respond_with(translation(&"Hola mundo 🙂 ".repeat(800)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/botfixture/sendMessage"))
        .respond_with(success())
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/botfixture/sendMessage"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"ok":false})))
        .expect(1)
        .mount(&server)
        .await;
    let db = common::test_pool().await;
    let chat = -(uuid::Uuid::new_v4().as_u128() as i64).saturating_abs();
    chat_config::upsert(&db, chat, "es", "en").await.unwrap();
    let inbound = fixture(chat, 8, InboundTelegramContent::Text("Hello world".into()));
    let state = AppState::new(config(&server.uri(), false, false), db.clone(), None).unwrap();
    let client = TelegramClient::mock(server.uri());
    assert!(
        process_with_client(state.clone(), inbound.clone(), client.clone())
            .await
            .is_err()
    );
    let status: String = sqlx::query_scalar(
        "SELECT status FROM message_delivery WHERE channel_id=$1 AND message_id='77'",
    )
    .bind(inbound.context_id())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(status, "uncertain");
    process_with_client(state, inbound, client).await.unwrap();
}

#[tokio::test]
async fn captions_and_voice_share_one_delivery_per_topic_without_running_commands() {
    let server = MockServer::start().await;
    let ogg = audio::convert(
        &[0; 3200],
        &[
            "-f", "s16le", "-ar", "16000", "-ac", "1", "-i", "pipe:0", "-c:a", "libopus", "-f",
            "ogg",
        ],
        audio::MAX_BYTES,
    )
    .await
    .unwrap();
    let file = json!({"ok":true,"result":{"file_id":"note","file_path":"note.ogg"}});
    let transcript = "Hello world 🙂 ".repeat(350);
    for (route, response, count) in [
        (
            "/botfixture/getFile",
            ResponseTemplate::new(200).set_body_json(file),
            2,
        ),
        (
            "/botfixture/note.ogg",
            ResponseTemplate::new(200).set_body_bytes(ogg),
            2,
        ),
        (
            "/audio/transcriptions",
            ResponseTemplate::new(200).set_body_string(transcript.clone()),
            2,
        ),
        ("/chat/completions", translation("Hola mundo"), 3),
        ("/botfixture/sendMessage", success(), 5),
        (
            "/audio/speech",
            ResponseTemplate::new(200).set_body_bytes(vec![0; 4800]),
            1,
        ),
        ("/botfixture/sendVoice", success(), 1),
    ] {
        Mock::given(path(route))
            .respond_with(response)
            .expect(count)
            .mount(&server)
            .await;
    }
    let db = common::test_pool().await;
    let chat = -(uuid::Uuid::new_v4().as_u128() as i64).saturating_abs();
    chat_config::upsert(&db, chat, "es", "en").await.unwrap();
    let client = TelegramClient::mock(server.uri());
    let caption = "!quip translation deactivate";
    for (topic, stt, tts) in [(11, false, false), (12, true, false), (13, true, true)] {
        let state = AppState::new(config(&server.uri(), stt, tts), db.clone(), None).unwrap();
        let inbound = fixture(
            chat,
            topic,
            InboundTelegramContent::Voice {
                file_id: "note".into(),
                mime_type: None,
                caption: Some(caption.into()),
            },
        );
        for _ in 0..2 {
            process_with_client(state.clone(), inbound.clone(), client.clone())
                .await
                .unwrap();
        }
        let history = get_history(&db, &inbound.context_id()).await.unwrap();
        assert_eq!(history.len(), 1);
        let original = if stt {
            format!("{caption}\n{}", transcript.trim())
        } else {
            caption.to_owned()
        };
        assert_eq!(history[0].user_msg, original);
        let requests = server.received_requests().await.unwrap();
        let mut joined = String::new();
        for request in requests
            .iter()
            .filter(|r| r.url.path().ends_with("sendMessage"))
        {
            let body = request.body_json::<Value>().unwrap();
            if body["message_thread_id"] == topic {
                joined.push_str(body["text"].as_str().unwrap());
            }
        }
        let mut expected = format_compact_translation("es", "Hola mundo");
        if stt {
            expected.push_str(&format!("\n🎙️ {original}"));
        }
        assert_eq!(joined, expected);
    }
    assert!(
        chat_config::get(&db, chat)
            .await
            .unwrap()
            .unwrap()
            .translation_enabled
    );
    let requests = server.received_requests().await.unwrap();
    let last = requests.last().unwrap();
    assert_eq!(last.url.path(), "/botfixture/sendVoice");
    let form = String::from_utf8_lossy(&last.body);
    assert!(form.contains("name=\"message_thread_id\"\r\n\r\n13\r\n"));
    assert!(form.contains(r#"{"message_id":77}"#));
}

#[tokio::test]
async fn full_topic_queue_does_not_block_a_sibling_in_the_same_allowed_chat() {
    use crate::core::work::Kind;
    let config = AppConfig::from_pairs([
        ("DATABASE_URL", "unused"),
        ("TELEGRAM_BOT_TOKEN", "fixture"),
        ("TELEGRAM_WEBHOOK_SECRET", "fixture"),
        ("TELEGRAM_ALLOWED_CHAT_IDS", "-42"),
    ])
    .unwrap();
    let state = AppState::for_tests_with_config(config).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(TELEGRAM_WEBHOOK_SECRET_HEADER, "fixture".parse().unwrap());
    let busy = fixture(-42, 11, InboundTelegramContent::Text("hello".into()));
    // This current-thread test fills the queue before yielding to any worker.
    for user in 0..16 {
        assert!(state.work.submit(
            telegram_context_id(busy.chat_id),
            busy.context_id(),
            format!("worker:{user}"),
            Kind::Translation,
            async {},
        ));
    }
    for (topic, expected) in [(11, StatusCode::TOO_MANY_REQUESTS), (12, StatusCode::OK)] {
        let update = serde_json::from_value(json!({
            "update_id": 1,
            "message": {
                "message_id": 77, "is_topic_message": true, "message_thread_id": topic,
                "from": {"id": 7, "is_bot": false, "first_name": "Demo"},
                "chat": {"id": -42, "type": "supergroup"}, "text": "hello"
            }
        }))
        .unwrap();
        let result = telegram_webhook(State(state.clone()), headers.clone(), Json(update)).await;
        assert_eq!(result.ok().map(|response| response.0), Some(expected));
    }
}

#[tokio::test]
async fn failed_audio_still_translates_the_caption_once() {
    let server = MockServer::start().await;
    for (route, response) in [
        ("/botfixture/getFile", ResponseTemplate::new(503)),
        ("/chat/completions", translation("Hola mundo")),
        ("/botfixture/sendMessage", success()),
    ] {
        Mock::given(path(route))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
    }
    let pool = common::test_pool().await;
    let chat = -(uuid::Uuid::new_v4().as_u128() as i64).saturating_abs();
    chat_config::upsert(&pool, chat, "es", "en").await.unwrap();
    let state = AppState::new(config(&server.uri(), true, true), pool.clone(), None).unwrap();
    let inbound = fixture(
        chat,
        3,
        InboundTelegramContent::Voice {
            file_id: "note".into(),
            caption: Some("Hello world".into()),
            mime_type: None,
        },
    );
    for _ in 0..2 {
        process_with_client(
            state.clone(),
            inbound.clone(),
            TelegramClient::mock(server.uri()),
        )
        .await
        .unwrap();
    }
    assert_eq!(
        get_history(&pool, &inbound.context_id()).await.unwrap()[0].user_msg,
        "Hello world"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[test]
fn both_answers_precede_oversized_bilingual_questions() {
    let response = ChatResponse {
        question_a: "a".repeat(2200),
        question_b: "b".repeat(2200),
        answer_a: "First answer".into(),
        answer_b: "Second answer".into(),
        model_used: "fixture".into(),
    };
    let body = mention_reply_text("es", "en", &response, "Demo");
    assert!(body.encode_utf16().count() > 4096);
    assert!(body.find("First answer").unwrap() < body.find("❓").unwrap());
    assert!(body.find("Second answer").unwrap() < body.find("❓").unwrap());
}

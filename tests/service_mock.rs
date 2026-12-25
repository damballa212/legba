use legba::core::{
    config::AppConfig,
    translation::{
        TranslationEventRepository, TranslationPlatform, TranslationSourceType,
        TranslationValidationStatus, get_history, service,
    },
};
mod common;
use common::test_pool;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

fn mock_config(mock_url: &str) -> AppConfig {
    AppConfig::from_pairs([
        ("APP_HOST", "127.0.0.1"),
        ("APP_PORT", "0"),
        ("DATABASE_URL", "postgres://unused@localhost/unused"),
        ("DISCORD_BOT_TOKEN", "test-token"),
        ("API_ADMIN_TOKEN", "test-admin"),
        ("RUST_LOG", "warn"),
        ("AI_ENABLED", "true"),
        ("TRANSLATION_API_KEY", "test-key"),
        ("TRANSLATION_MODEL", "test-primary"),
        ("TRANSLATION_BASE_URL", mock_url),
        ("TRANSLATION_FALLBACK_MODEL", "test-fallback"),
        ("TRANSLATION_FALLBACK_BASE_URL", mock_url),
        ("TRANSLATION_FALLBACK_API_KEY", "test-key"),
    ])
    .expect("valid test config")
}

fn openai_chat_response(content: &str) -> serde_json::Value {
    serde_json::json!({
        "choices": [{
            "message": {
                "content": content
            }
        }]
    })
}

#[tokio::test]
async fn service_records_rejected_audit_when_model_returns_same_language() {
    let pool = test_pool().await;

    let mock_server = MockServer::start().await;

    // Same-language output should be rejected.
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(openai_chat_response(
                r#"{"translated":"Хаха да ладно, забудем","source_lang":"ru"}"#,
            )),
        )
        .expect(2) // primary + fallback both return same bad response
        .mount(&mock_server)
        .await;

    let mut config = mock_config(&mock_server.uri());
    config.history_enabled = true;
    let channel_id = format!("mock-rejected-{}", uuid::Uuid::new_v4());

    let req = service::TranslationRequest {
        text: "Хаха да ладно, забудем".to_owned(),
        lang_a: "es".to_owned(),
        lang_b: "ru".to_owned(),
        extra_langs: vec![],
        channel_id: channel_id.clone(),
        user_id: Some("user-1".to_owned()),
        display_name: Some("TestUser".to_owned()),
        message_id: Some("msg-1".to_owned()),
        platform: TranslationPlatform::Discord,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };

    let result = service::translate(&config, Some(&pool), &req).await;
    assert!(
        result.is_err(),
        "should fail when all models return same-language output"
    );

    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected 1 failed audit event");
    assert_eq!(
        events[0].validation_status,
        TranslationValidationStatus::Failed
    );
    assert_minimal_event(&pool, events[0].id).await;
    assert_eq!(events[0].channel_id, channel_id);

    assert!(events[0].latency_ms.is_some());

    // No history should be written for rejected/failed translations
    let history = get_history(&pool, &channel_id).await.unwrap();
    assert!(
        history.is_empty(),
        "no history should be written for failed translations"
    );
}

#[tokio::test]
async fn service_records_failed_audit_when_all_models_error() {
    let pool = test_pool().await;

    let mock_server = MockServer::start().await;

    // All models return 500
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(500).set_body_string("Internal Server Error"))
        .mount(&mock_server)
        .await;

    let mut config = mock_config(&mock_server.uri());
    config.history_enabled = true;
    let channel_id = format!("mock-failed-{}", uuid::Uuid::new_v4());

    let req = service::TranslationRequest {
        text: "Hola mundo".to_owned(),
        lang_a: "es".to_owned(),
        lang_b: "ru".to_owned(),
        extra_langs: vec![],
        channel_id: channel_id.clone(),
        user_id: Some("user-2".to_owned()),
        display_name: Some("FailUser".to_owned()),
        message_id: None,
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };

    let result = service::translate(&config, Some(&pool), &req).await;
    assert!(result.is_err(), "should fail when all models return 500");

    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected 1 failed audit event");
    assert_eq!(
        events[0].validation_status,
        TranslationValidationStatus::Failed
    );
    assert_minimal_event(&pool, events[0].id).await;

    let history = get_history(&pool, &channel_id).await.unwrap();
    assert!(history.is_empty(), "no history for failed translations");
}

#[tokio::test]
async fn service_records_successful_fallback_model() {
    let pool = test_pool().await;

    let mock_server = MockServer::start().await;

    // First call (primary) returns 500, second call (fallback) succeeds
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(500).set_body_string("primary down"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(openai_chat_response(
                r#"{"translated":"Привет, как дела?","source_lang":"es"}"#,
            )),
        )
        .expect(1)
        .mount(&mock_server)
        .await;

    let mut config = mock_config(&mock_server.uri());
    config.history_enabled = true;
    let channel_id = format!("mock-fallback-{}", uuid::Uuid::new_v4());

    let req = service::TranslationRequest {
        text: "Hola, ¿cómo estás?".to_owned(),
        lang_a: "es".to_owned(),
        lang_b: "ru".to_owned(),
        extra_langs: vec![],
        channel_id: channel_id.clone(),
        user_id: Some("user-3".to_owned()),
        display_name: Some("FallbackUser".to_owned()),
        message_id: None,
        platform: TranslationPlatform::Discord,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };

    let result = service::translate(&config, Some(&pool), &req).await;
    assert!(result.is_ok(), "should succeed via fallback");
    let result = result.unwrap();
    assert_eq!(result.target_lang, "ru");
    assert_eq!(result.model_used, "test-fallback");
    let speaker: (String, Option<String>) = sqlx::query_as(
        "SELECT lang, display_name FROM translation_speakers WHERE channel_id = $1 AND user_id = $2"
    ).bind(&channel_id).bind("user-3").fetch_one(&pool).await.unwrap();
    assert_eq!(speaker, ("es".to_owned(), None));

    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected 1 accepted audit event");
    assert_eq!(
        events[0].validation_status,
        TranslationValidationStatus::Accepted
    );
    assert_eq!(events[0].model_used.as_deref(), Some("test-fallback"));
    assert_minimal_event(&pool, events[0].id).await;

    let history = get_history(&pool, &channel_id).await.unwrap();
    assert_eq!(
        history.len(),
        1,
        "accepted via fallback should write history"
    );
}

async fn assert_minimal_event(pool: &sqlx::PgPool, id: uuid::Uuid) {
    let minimal: bool = sqlx::query_scalar(
        "SELECT input_text IS NULL AND output_text IS NULL AND message_id IS NULL
            AND user_id IS NULL AND display_name IS NULL AND home_lang IS NULL
            AND validation_error IS NULL AND fallback_chain = '[]'::jsonb
         FROM translation_events WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(minimal);
}

#[tokio::test]
async fn memory_requires_opt_in_and_is_scoped_to_the_channel_and_sender() {
    use legba::core::translation::{get_speakers, push_history, update_speaker};
    let pool = test_pool().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(openai_chat_response(
                r#"{"translated":"Привет, как дела?","source_lang":"es"}"#,
            )),
        )
        .expect(4)
        .mount(&server)
        .await;
    let mut config = mock_config(&server.uri());
    assert!(!config.history_enabled);
    let id = uuid::Uuid::new_v4();
    let channel = format!("discord:{id}");
    let other = format!("telegram:{id}");
    let mut req = service::TranslationRequest {
        text: "Hola, ¿cómo estás?".into(),
        lang_a: "es".into(),
        lang_b: "ru".into(),
        extra_langs: vec![],
        channel_id: channel.clone(),
        user_id: Some("private-id".into()),
        display_name: Some("private-name".into()),
        message_id: Some("private-message".into()),
        platform: TranslationPlatform::Discord,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };
    let repo = TranslationEventRepository::new(pool.clone());
    service::translate(&config, Some(&pool), &req)
        .await
        .unwrap();
    assert!(get_history(&pool, &channel).await.unwrap().is_empty());
    assert!(get_speakers(&pool, &channel).await.unwrap().is_empty());
    let events = repo.recent_for_channel(&channel, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_minimal_event(&pool, events[0].id).await;

    push_history(&pool, &channel, "local-input", "local-output")
        .await
        .unwrap();
    push_history(&pool, &other, "foreign-input", "foreign-output")
        .await
        .unwrap();
    update_speaker(&pool, &channel, "private-id", "es", 7)
        .await
        .unwrap();
    update_speaker(&pool, &channel, "another-id", "ja", 7)
        .await
        .unwrap();
    update_speaker(&pool, &other, "private-id", "ru", 7)
        .await
        .unwrap();
    service::translate(&config, Some(&pool), &req)
        .await
        .unwrap();
    assert_eq!(get_history(&pool, &channel).await.unwrap().len(), 1);

    config.history_enabled = true;
    service::translate(&config, Some(&pool), &req)
        .await
        .unwrap();
    assert_eq!(get_history(&pool, &channel).await.unwrap().len(), 2);
    let unnamed: bool = sqlx::query_scalar(
        "SELECT display_name IS NULL FROM translation_speakers WHERE channel_id = $1 AND user_id = 'private-id'"
    ).bind(&channel).fetch_one(&pool).await.unwrap();
    assert!(unnamed);

    req.channel_id = "   ".to_owned();
    service::translate(&config, Some(&pool), &req)
        .await
        .unwrap();
    let empty: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT FROM translation_events WHERE channel_id = $1)
            AND NOT EXISTS (SELECT FROM translation_history WHERE channel_id = $1)
            AND NOT EXISTS (SELECT FROM translation_speakers WHERE channel_id = $1)",
    )
    .bind(&req.channel_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(empty);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 4);
    for (index, request) in requests.iter().enumerate() {
        let body: serde_json::Value = request.body_json().unwrap();
        let messages = body["messages"].as_array().unwrap();
        let prompt = body["messages"].to_string();
        assert!(!prompt.contains("private-") && !prompt.contains("another-id"));
        assert!(!prompt.contains("foreign-"));
        assert_eq!(prompt.contains("local-input"), index == 2);
        assert_eq!(prompt.contains("local-output"), index == 2);
        assert_eq!(prompt.contains("Sender language hint:"), index == 2);
        if index == 2 {
            assert!(prompt.contains("Sender language hint: Spanish."));
        }
        for message in messages.iter().filter(|m| m["role"] == "system") {
            assert!(!message.to_string().contains("local-"));
        }
    }
}

use discord_ai_admin::core::{
    config::AppConfig,
    translation::{
        TranslationEventRepository, TranslationPlatform, TranslationSourceType,
        TranslationValidationStatus, get_history, service,
    },
};
use sqlx::postgres::PgPoolOptions;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

async fn test_pool() -> Option<sqlx::PgPool> {
    let db_url = std::env::var("DATABASE_URL").ok();
    dotenvy::dotenv().ok();
    let db_url = db_url.or_else(|| std::env::var("DATABASE_URL").ok())?;
    let connect_fut = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect(&db_url);
    let pool = tokio::time::timeout(std::time::Duration::from_secs(10), connect_fut)
        .await
        .ok()?
        .ok()?;
    sqlx::query("SELECT 1").execute(&pool).await.ok()?;
    Some(pool)
}

fn mock_config(mock_url: &str) -> AppConfig {
    AppConfig::from_pairs([
        ("APP_HOST", "127.0.0.1"),
        ("APP_PORT", "0"),
        ("DATABASE_URL", "postgres://unused@localhost/unused"),
        ("DISCORD_BOT_TOKEN", "test-token"),
        ("API_ADMIN_TOKEN", "test-admin"),
        ("RUST_LOG", "warn"),
        ("AI_ENABLED", "true"),
        ("OPENAI_API_KEY", "test-key"),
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
    let Some(pool) = test_pool().await else {
        eprintln!("skipping: DATABASE_URL unavailable");
        return;
    };

    let mock_server = MockServer::start().await;

    // Model returns Spanish output for a Russian input — same-language, should be rejected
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

    let config = mock_config(&mock_server.uri());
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

    // Wait for background audit write
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected 1 failed audit event");
    assert_eq!(
        events[0].validation_status,
        TranslationValidationStatus::Failed
    );
    assert!(events[0].validation_error.is_some());
    assert_eq!(events[0].channel_id, channel_id);
    assert_eq!(events[0].user_id.as_deref(), Some("user-1"));
    assert!(events[0].latency_ms.is_some());

    // No history should be written for rejected/failed translations
    let history = get_history(&pool, &channel_id).await.unwrap();
    assert!(
        history.is_empty(),
        "no history should be written for failed translations"
    );

    println!(
        "rejected audit: status={:?} error={:?}",
        events[0].validation_status, events[0].validation_error
    );
}

#[tokio::test]
async fn service_records_failed_audit_when_all_models_error() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping: DATABASE_URL unavailable");
        return;
    };

    let mock_server = MockServer::start().await;

    // All models return 500
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(500).set_body_string("Internal Server Error"))
        .mount(&mock_server)
        .await;

    let config = mock_config(&mock_server.uri());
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

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected 1 failed audit event");
    assert_eq!(
        events[0].validation_status,
        TranslationValidationStatus::Failed
    );
    assert!(events[0].validation_error.is_some());

    let history = get_history(&pool, &channel_id).await.unwrap();
    assert!(history.is_empty(), "no history for failed translations");

    println!(
        "failed audit: status={:?} error={:?}",
        events[0].validation_status, events[0].validation_error
    );
}

#[tokio::test]
async fn service_records_fallback_chain_when_primary_fails_and_fallback_succeeds() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping: DATABASE_URL unavailable");
        return;
    };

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

    let config = mock_config(&mock_server.uri());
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

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected 1 accepted audit event");
    assert_eq!(
        events[0].validation_status,
        TranslationValidationStatus::Accepted
    );
    assert_eq!(events[0].model_used.as_deref(), Some("test-fallback"));
    assert!(events[0].output_text.is_some());

    let history = get_history(&pool, &channel_id).await.unwrap();
    assert_eq!(
        history.len(),
        1,
        "accepted via fallback should write history"
    );

    println!(
        "fallback audit: model={:?} translated='{}'",
        events[0].model_used,
        events[0].output_text.as_deref().unwrap_or("")
    );
}

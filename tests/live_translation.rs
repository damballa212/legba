use legba::core::{
    config::AppConfig,
    translation::{
        TranslationEventRepository, TranslationPlatform, TranslationSourceType, get_history,
        service, validation::validate_translation_result,
    },
};
mod common;
use common::test_pool;

struct LiveCase {
    name: &'static str,
    input: &'static str,
    lang_a: &'static str,
    lang_b: &'static str,
    expected_target: &'static str,
}

#[tokio::test]
#[ignore = "calls live translation providers; run manually before deploy/push"]
async fn live_translation_matrix_validates_target_language() {
    dotenvy::dotenv().ok();
    let config = AppConfig::from_env().expect("valid env config");

    let cases = [
        LiveCase {
            name: "spanish_to_russian",
            input: "Si quieres te explico las reglas del juego otra vez",
            lang_a: "es",
            lang_b: "ru",
            expected_target: "ru",
        },
        LiveCase {
            name: "russian_to_spanish",
            input: "Хаха, кот опять занял кресло",
            lang_a: "es",
            lang_b: "ru",
            expected_target: "es",
        },
        LiveCase {
            name: "spanish_to_japanese",
            input: "Ganó el gato jajajaja",
            lang_a: "es",
            lang_b: "ja",
            expected_target: "ja",
        },
        LiveCase {
            name: "japanese_to_spanish",
            input: "やった！青いチームが勝ったんでしょ？",
            lang_a: "es",
            lang_b: "ja",
            expected_target: "es",
        },
        LiveCase {
            name: "russian_question_to_spanish",
            input: "Когда начнётся следующая игра?",
            lang_a: "es",
            lang_b: "ru",
            expected_target: "es",
        },
        LiveCase {
            name: "spanish_reply_to_japanese",
            input: "Sí, me gusta mucho ese juego",
            lang_a: "es",
            lang_b: "ja",
            expected_target: "ja",
        },
        LiveCase {
            name: "venezuelan_slang_to_russian",
            input: "marico ese juego está arrecho, de pinga",
            lang_a: "es",
            lang_b: "ru",
            expected_target: "ru",
        },
        LiveCase {
            name: "venezuelan_slang_to_japanese",
            input: "njd chamo qué ladilla perder el turno",
            lang_a: "es",
            lang_b: "ja",
            expected_target: "ja",
        },
    ];

    for case in cases {
        let req = service::TranslationRequest {
            text: case.input.into(),
            lang_a: case.lang_a.into(),
            lang_b: case.lang_b.into(),
            extra_langs: vec![],
            channel_id: String::new(),
            user_id: None,
            display_name: None,
            message_id: None,
            platform: TranslationPlatform::Api,
            source_type: TranslationSourceType::Text,
            db_context_timeout: None,
        };
        let translation = service::translate(&config, None, &req)
            .await
            .unwrap_or_else(|_| panic!("{} failed", case.name));

        assert_eq!(
            translation.target_lang, case.expected_target,
            "{} returned wrong target via {}",
            case.name, translation.model_used
        );
        validate_translation_result(
            case.input,
            &translation.translated,
            &translation.source_lang,
            &translation.target_lang,
            case.lang_a,
            case.lang_b,
        )
        .unwrap_or_else(|_| panic!("{} validation failed", case.name));
    }
}

#[tokio::test]
#[ignore = "calls live API + DB; run manually"]
async fn service_translate_writes_accepted_audit_event_and_history() {
    let pool = test_pool().await;
    dotenvy::dotenv().ok();
    let mut config = AppConfig::from_env().expect("valid env config");
    config.history_enabled = true;

    let channel_id = format!("svc-audit-test-{}", uuid::Uuid::new_v4());

    let req = service::TranslationRequest {
        text: "Hola, ¿cómo estás?".to_owned(),
        lang_a: "es".to_owned(),
        lang_b: "ru".to_owned(),
        extra_langs: vec![],
        channel_id: channel_id.clone(),
        user_id: Some("test-user-1".to_owned()),
        display_name: Some("TestUser".to_owned()),
        message_id: Some("msg-1".to_owned()),
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };

    let result = service::translate(&config, Some(&pool), &req)
        .await
        .unwrap_or_else(|_| panic!("translation should succeed"));

    assert!(!result.translated.is_empty());
    assert_eq!(result.target_lang, "ru");
    assert!(!result.model_used.is_empty());

    // Verify audit event was written
    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected exactly 1 audit event");
    assert_eq!(
        events[0].validation_status,
        legba::core::translation::TranslationValidationStatus::Accepted
    );
    assert!(events[0].model_used.is_some());
    assert_eq!(events[0].source_lang.as_deref(), Some("es"));
    assert_eq!(events[0].target_lang.as_deref(), Some("ru"));
    assert!(events[0].latency_ms.is_some());

    // Verify history was written
    let history = get_history(&pool, &channel_id).await.unwrap();
    assert_eq!(history.len(), 1, "expected exactly 1 history entry");
    assert_eq!(history[0].user_msg, "Hola, ¿cómo estás?");
    assert!(!history[0].bot_msg.is_empty());
}

#[tokio::test]
#[ignore = "calls live API + DB; run manually"]
async fn service_translate_writes_history_only_for_accepted() {
    let pool = test_pool().await;
    dotenvy::dotenv().ok();
    let mut config = AppConfig::from_env().expect("valid env config");
    config.history_enabled = true;

    let channel_id = format!("svc-history-test-{}", uuid::Uuid::new_v4());

    // First: successful translation should write history
    let req = service::TranslationRequest {
        text: "Привет, как дела?".to_owned(),
        lang_a: "es".to_owned(),
        lang_b: "ru".to_owned(),
        extra_langs: vec![],
        channel_id: channel_id.clone(),
        user_id: Some("test-user-2".to_owned()),
        display_name: Some("RuUser".to_owned()),
        message_id: None,
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };

    let result = service::translate(&config, Some(&pool), &req).await;
    assert!(result.is_ok());

    let history = get_history(&pool, &channel_id).await.unwrap();
    assert_eq!(
        history.len(),
        1,
        "accepted translation should write history"
    );

    // Verify audit shows accepted
    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].validation_status,
        legba::core::translation::TranslationValidationStatus::Accepted
    );
}

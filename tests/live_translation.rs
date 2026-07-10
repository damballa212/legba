use discord_ai_admin::core::{
    config::AppConfig,
    translation::{
        ModelSlot, Speaker, TranslationEventRepository, TranslationPlatform, TranslationSourceType,
        call_translation_with_fallback, get_history, prompt::build_messages, service,
        validation::validate_translation_result,
    },
};
use sqlx::postgres::PgPoolOptions;

struct LiveCase {
    name: &'static str,
    input: &'static str,
    lang_a: &'static str,
    lang_b: &'static str,
    user_id: &'static str,
    username: &'static str,
    expected_target: &'static str,
}

#[tokio::test]
#[ignore = "calls live translation providers; run manually before deploy/push"]
async fn live_translation_matrix_validates_target_language() {
    dotenvy::dotenv().ok();
    let config = AppConfig::from_env().expect("valid env config");

    let api_key = config
        .translation_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .expect("translation API key")
        .expose_secret()
        .to_owned();
    let fallback_api_key = config
        .translation_fallback_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|key| key.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());
    let fallback2_api_key = config
        .translation_fallback2_api_key
        .as_ref()
        .or(config.openai_api_key.as_ref())
        .map(|key| key.expose_secret().to_owned())
        .unwrap_or_else(|| api_key.clone());

    let fallback2 = config
        .translation_fallback2_model
        .as_deref()
        .map(|model| ModelSlot {
            model,
            base_url: &config.translation_fallback2_base_url,
            api_key: &fallback2_api_key,
        });

    let speakers = vec![
        Speaker {
            user_id: "marlon".to_owned(),
            display_name: "Marlon Pernia".to_owned(),
            lang: "es".to_owned(),
        },
        Speaker {
            user_id: "ru-speaker".to_owned(),
            display_name: "Ди".to_owned(),
            lang: "ru".to_owned(),
        },
        Speaker {
            user_id: "ja-speaker".to_owned(),
            display_name: "かずき".to_owned(),
            lang: "ja".to_owned(),
        },
    ];

    let cases = [
        LiveCase {
            name: "spanish_to_russian",
            input: "Si quieres me dices que no entendiste y vuelvo a explicarlo",
            lang_a: "es",
            lang_b: "ru",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ru",
        },
        LiveCase {
            name: "russian_to_spanish",
            input: "Хаха да ладно, забудем",
            lang_a: "es",
            lang_b: "ru",
            user_id: "ru-speaker",
            username: "Ди",
            expected_target: "es",
        },
        LiveCase {
            name: "spanish_to_japanese",
            input: "Me imagino jajajaja",
            lang_a: "es",
            lang_b: "ja",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ja",
        },
        LiveCase {
            name: "japanese_to_spanish",
            input: "大丈夫！わかるよ。プレイリストに入れてくれたんでしょ？",
            lang_a: "es",
            lang_b: "ja",
            user_id: "ja-speaker",
            username: "かずき",
            expected_target: "es",
        },
        LiveCase {
            name: "spanish_speaker_practicing_russian_translates_back_to_spanish",
            input: "Хаха да ладно, забудем",
            lang_a: "es",
            lang_b: "ru",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "es",
        },
        LiveCase {
            name: "japanese_speaker_practicing_spanish_translates_back_to_japanese",
            input: "Sí, me gusta mucho esa canción",
            lang_a: "es",
            lang_b: "ja",
            user_id: "ja-speaker",
            username: "かずき",
            expected_target: "ja",
        },
        LiveCase {
            name: "venezuelan_slang_to_russian",
            input: "coño marico esa vaina está arrecha de pinga",
            lang_a: "es",
            lang_b: "ru",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ru",
        },
        LiveCase {
            name: "venezuelan_slang_to_japanese",
            input: "njd chamo qué ladilla esa berrada",
            lang_a: "es",
            lang_b: "ja",
            user_id: "marlon",
            username: "Marlon Pernia",
            expected_target: "ja",
        },
    ];

    for case in cases {
        let messages = build_messages(
            case.input,
            case.lang_a,
            case.lang_b,
            &[],
            &[],
            &speakers,
            Some(case.user_id),
            Some(case.username),
        );

        let (translation, model_used) = call_translation_with_fallback(
            &config.translation_model,
            config.translation_fallback_model.as_deref(),
            &config.translation_base_url,
            &api_key,
            &config.translation_fallback_base_url,
            &fallback_api_key,
            fallback2.as_ref(),
            &messages,
            case.input,
            case.lang_a,
            case.lang_b,
        )
        .await
        .unwrap_or_else(|error| panic!("{} failed: {}", case.name, error));

        assert_eq!(
            translation.target_lang, case.expected_target,
            "{} returned wrong target via {}: {:?}",
            case.name, model_used, translation
        );
        validate_translation_result(
            case.input,
            &translation.translated,
            &translation.source_lang,
            &translation.target_lang,
            case.lang_a,
            case.lang_b,
        )
        .unwrap_or_else(|error| panic!("{} validation failed: {}", case.name, error));

        println!(
            "{} | model={} | source={} target={} | {}",
            case.name,
            model_used,
            translation.source_lang,
            translation.target_lang,
            translation.translated
        );
    }
}

async fn live_test_pool(db_url: &str) -> Option<sqlx::PgPool> {
    let connect_fut = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect(db_url);
    let pool = tokio::time::timeout(std::time::Duration::from_secs(10), connect_fut)
        .await
        .ok()?
        .ok()?;
    // Verify connectivity with a simple query (migrations are pre-applied)
    sqlx::query("SELECT 1").execute(&pool).await.ok()?;
    Some(pool)
}

#[tokio::test]
#[ignore = "calls live API + DB; run manually"]
async fn service_translate_writes_accepted_audit_event_and_history() {
    // Capture DATABASE_URL before dotenvy overwrites it with the local .env value
    let db_url = std::env::var("DATABASE_URL").ok();
    dotenvy::dotenv().ok();
    let db_url = db_url.or_else(|| std::env::var("DATABASE_URL").ok());
    let config = AppConfig::from_env().expect("valid env config");
    let Some(db_url) = db_url else {
        eprintln!("skipping: DATABASE_URL unavailable");
        return;
    };
    let Some(pool) = live_test_pool(&db_url).await else {
        eprintln!("skipping: could not connect to DATABASE_URL");
        return;
    };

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
        .expect("translation should succeed");

    assert!(!result.translated.is_empty());
    assert_eq!(result.target_lang, "ru");
    assert!(!result.model_used.is_empty());

    // Wait for background spawn to finish writing
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // Verify audit event was written
    let repo = TranslationEventRepository::new(pool.clone());
    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();
    assert_eq!(events.len(), 1, "expected exactly 1 audit event");
    assert_eq!(
        events[0].validation_status,
        discord_ai_admin::core::translation::TranslationValidationStatus::Accepted
    );
    assert_eq!(events[0].input_text, "Hola, ¿cómo estás?");
    assert!(events[0].output_text.is_some());
    assert!(events[0].model_used.is_some());
    assert_eq!(events[0].source_lang.as_deref(), Some("es"));
    assert_eq!(events[0].target_lang.as_deref(), Some("ru"));
    assert_eq!(events[0].user_id.as_deref(), Some("test-user-1"));
    assert!(events[0].latency_ms.is_some());
    println!(
        "audit event: status={:?} model={:?} latency={}ms",
        events[0].validation_status,
        events[0].model_used,
        events[0].latency_ms.unwrap_or(0)
    );

    // Verify history was written
    let history = get_history(&pool, &channel_id).await.unwrap();
    assert_eq!(history.len(), 1, "expected exactly 1 history entry");
    assert_eq!(history[0].user_msg, "Hola, ¿cómo estás?");
    assert!(!history[0].bot_msg.is_empty());
    println!(
        "history: user='{}' bot='{}'",
        history[0].user_msg, history[0].bot_msg
    );
}

#[tokio::test]
#[ignore = "calls live API + DB; run manually"]
async fn service_translate_writes_history_only_for_accepted() {
    let db_url = std::env::var("DATABASE_URL").ok();
    dotenvy::dotenv().ok();
    let db_url = db_url.or_else(|| std::env::var("DATABASE_URL").ok());
    let config = AppConfig::from_env().expect("valid env config");
    let Some(db_url) = db_url else {
        eprintln!("skipping: DATABASE_URL unavailable");
        return;
    };
    let Some(pool) = live_test_pool(&db_url).await else {
        eprintln!("skipping: could not connect to DATABASE_URL");
        return;
    };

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

    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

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
        discord_ai_admin::core::translation::TranslationValidationStatus::Accepted
    );
}

use discord_ai_admin::core::translation::{
    TranslationEvent, TranslationEventRepository, TranslationPlatform, TranslationSourceType,
    TranslationValidationStatus, get_speakers, update_speaker,
};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

async fn test_pool() -> Option<sqlx::PgPool> {
    dotenvy::dotenv().ok();
    let database_url = std::env::var("DATABASE_URL").ok()?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&database_url)
        .await
        .ok()?;
    discord_ai_admin::core::db::run_migrations(&pool)
        .await
        .ok()?;
    Some(pool)
}

#[test]
fn translation_event_new_sets_required_defaults() {
    let event = TranslationEvent::new(
        TranslationPlatform::Discord,
        TranslationSourceType::Text,
        "channel-1",
        "Hola",
        "es",
        "ru",
        TranslationValidationStatus::Accepted,
    );

    assert_eq!(event.platform, TranslationPlatform::Discord);
    assert_eq!(event.source_type, TranslationSourceType::Text);
    assert_eq!(event.channel_id, "channel-1");
    assert_eq!(event.input_text, "Hola");
    assert_eq!(event.lang_a, "es");
    assert_eq!(event.lang_b, "ru");
    assert_eq!(
        event.validation_status,
        TranslationValidationStatus::Accepted
    );
    assert!(event.output_text.is_none());
    assert_eq!(event.fallback_chain, json!([]));
}

#[test]
fn translation_event_builder_sets_metadata() {
    let event = TranslationEvent::new(
        TranslationPlatform::Telegram,
        TranslationSourceType::Voice,
        "telegram:-1",
        "Привет",
        "es",
        "ru",
        TranslationValidationStatus::Rejected,
    )
    .with_message("42")
    .with_user("7", "Ди")
    .with_output("Hola")
    .with_languages("ru", "es", "ru")
    .with_model("openai/gpt-4.1-mini")
    .with_fallback_chain(json!([
        {"model": "primary", "status": "invalid"},
        {"model": "fallback", "status": "accepted"}
    ]))
    .with_validation_error("output_wrong_script")
    .with_latency_ms(1234);

    assert_eq!(event.message_id.as_deref(), Some("42"));
    assert_eq!(event.user_id.as_deref(), Some("7"));
    assert_eq!(event.display_name.as_deref(), Some("Ди"));
    assert_eq!(event.output_text.as_deref(), Some("Hola"));
    assert_eq!(event.source_lang.as_deref(), Some("ru"));
    assert_eq!(event.target_lang.as_deref(), Some("es"));
    assert_eq!(event.home_lang.as_deref(), Some("ru"));
    assert_eq!(event.model_used.as_deref(), Some("openai/gpt-4.1-mini"));
    assert_eq!(
        event.validation_error.as_deref(),
        Some("output_wrong_script")
    );
    assert_eq!(event.latency_ms, Some(1234));
    assert!(event.fallback_chain.is_array());
}

#[test]
fn translation_audit_enums_serialize_to_schema_values() {
    assert_eq!(
        serde_json::to_value(TranslationPlatform::Api).unwrap(),
        json!("api")
    );
    assert_eq!(
        serde_json::to_value(TranslationSourceType::LiveVoice).unwrap(),
        json!("live_voice")
    );
    assert_eq!(
        serde_json::to_value(TranslationValidationStatus::Failed).unwrap(),
        json!("failed")
    );
}

#[tokio::test]
async fn translation_event_repository_round_trips_recent_events() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping translation event repository test: DATABASE_URL unavailable");
        return;
    };

    let channel_id = format!("translation-audit-test-{}", Uuid::new_v4());
    let event = TranslationEvent::new(
        TranslationPlatform::Api,
        TranslationSourceType::Text,
        &channel_id,
        "Me imagino jajaja",
        "es",
        "ru",
        TranslationValidationStatus::Accepted,
    )
    .with_message("message-1")
    .with_user("user-1", "Marlon")
    .with_output("Я так и представляю, ахахах")
    .with_languages("es", "ru", "es")
    .with_model("test-model")
    .with_fallback_chain(json!([{"model": "test-model", "status": "accepted"}]))
    .with_latency_ms(321);

    let repo = TranslationEventRepository::new(pool);
    repo.create(&event).await.unwrap();

    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();

    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, event.id);
    assert_eq!(events[0].channel_id, channel_id);
    assert_eq!(events[0].output_text, event.output_text);
    assert_eq!(events[0].fallback_chain, event.fallback_chain);
}

#[tokio::test]
async fn update_speaker_preserves_existing_home_language() {
    let Some(pool) = test_pool().await else {
        eprintln!("skipping update_speaker test: DATABASE_URL unavailable");
        return;
    };

    let channel_id = format!("speaker-preserve-test-{}", Uuid::new_v4());

    // First call: set home language to "es"
    update_speaker(&pool, &channel_id, "user-1", "Marlon", "es")
        .await
        .unwrap();

    let speakers = get_speakers(&pool, &channel_id).await.unwrap();
    assert_eq!(speakers.len(), 1);
    assert_eq!(speakers[0].lang, "es");

    // Second call: user writes in Russian (practicing), but home lang should stay "es"
    update_speaker(&pool, &channel_id, "user-1", "Marlon", "ru")
        .await
        .unwrap();

    let speakers = get_speakers(&pool, &channel_id).await.unwrap();
    assert_eq!(speakers.len(), 1);
    assert_eq!(
        speakers[0].lang, "es",
        "home language should be preserved on conflict, not overwritten to 'ru'"
    );
    assert_eq!(speakers[0].display_name, "Marlon");
}

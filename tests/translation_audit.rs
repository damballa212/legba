use legba::core::translation::{
    TranslationEvent, TranslationEventRepository, TranslationPlatform, TranslationSourceType,
    TranslationValidationStatus, get_speakers, update_speaker,
};
use serde_json::json;
mod common;
use common::test_pool;
use uuid::Uuid;

#[test]
fn translation_event_new_sets_required_defaults() {
    let event = TranslationEvent::new(
        TranslationPlatform::Discord,
        TranslationSourceType::Text,
        "channel-1",
        "es",
        "ru",
        TranslationValidationStatus::Accepted,
    );

    assert_eq!(event.platform, TranslationPlatform::Discord);
    assert_eq!(event.source_type, TranslationSourceType::Text);
    assert_eq!(event.channel_id, "channel-1");
    assert_eq!(event.lang_a, "es");
    assert_eq!(event.lang_b, "ru");
    assert_eq!(
        event.validation_status,
        TranslationValidationStatus::Accepted
    );
}

#[test]
fn translation_event_builder_sets_metadata() {
    let event = TranslationEvent::new(
        TranslationPlatform::Telegram,
        TranslationSourceType::Voice,
        "telegram:-1",
        "es",
        "ru",
        TranslationValidationStatus::Rejected,
    )
    .with_languages("ru", "es")
    .with_model("openai/gpt-4.1-mini")
    .with_latency_ms(1234);

    assert_eq!(event.source_lang.as_deref(), Some("ru"));
    assert_eq!(event.target_lang.as_deref(), Some("es"));
    assert_eq!(event.model_used.as_deref(), Some("openai/gpt-4.1-mini"));
    assert_eq!(event.latency_ms, Some(1234));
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
    let pool = test_pool().await;

    let channel_id = format!("translation-audit-test-{}", Uuid::new_v4());
    let event = TranslationEvent::new(
        TranslationPlatform::Api,
        TranslationSourceType::Text,
        &channel_id,
        "es",
        "ru",
        TranslationValidationStatus::Accepted,
    )
    .with_languages("es", "ru")
    .with_model("test-model")
    .with_latency_ms(321);

    let repo = TranslationEventRepository::new(pool);
    repo.create(&event).await.unwrap();

    let events = repo.recent_for_channel(&channel_id, 10).await.unwrap();

    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, event.id);
    assert_eq!(events[0].channel_id, channel_id);
    assert_eq!(events[0].model_used, event.model_used);
}

#[tokio::test]
async fn update_speaker_preserves_existing_home_language() {
    let pool = test_pool().await;

    let channel_id = format!("speaker-preserve-test-{}", Uuid::new_v4());

    // First call: set home language to "es"
    update_speaker(&pool, &channel_id, "user-1", "es", 7)
        .await
        .unwrap();

    let speakers = get_speakers(&pool, &channel_id).await.unwrap();
    assert_eq!(speakers.len(), 1);
    assert_eq!(speakers[0].lang, "es");

    // Second call: user writes in Russian (practicing), but home lang should stay "es"
    update_speaker(&pool, &channel_id, "user-1", "ru", 7)
        .await
        .unwrap();

    let speakers = get_speakers(&pool, &channel_id).await.unwrap();
    assert_eq!(speakers.len(), 1);
    assert_eq!(
        speakers[0].lang, "es",
        "home language should be preserved on conflict, not overwritten to 'ru'"
    );
}

#[tokio::test]
async fn purge_removes_only_expired_translation_records() {
    use legba::core::translation::{get_history, history::purge_expired, push_history};
    use sqlx::Executor;

    // Keep the global purge isolated even when other tests share the database.
    let migrated = test_pool().await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|conn, _| Box::pin(async move {
            conn.execute("
                CREATE TEMP TABLE translation_history (LIKE public.translation_history INCLUDING ALL);
                CREATE TEMP SEQUENCE test_history_id;
                ALTER TABLE pg_temp.translation_history ALTER COLUMN id SET DEFAULT nextval('pg_temp.test_history_id');
                CREATE TEMP TABLE translation_speakers (LIKE public.translation_speakers INCLUDING ALL);
                CREATE TEMP TABLE translation_events (LIKE public.translation_events INCLUDING ALL);
                CREATE TEMP TABLE quip_links (LIKE public.quip_links INCLUDING ALL);
                SET search_path = pg_temp, public;
            ").await?;
            Ok(())
        }))
        .connect_with(migrated.connect_options().as_ref().clone()).await.unwrap();

    let repo = TranslationEventRepository::new(pool.clone());
    for channel in ["old", "recent"] {
        push_history(&pool, channel, "hola", "hello").await.unwrap();
        update_speaker(&pool, channel, "sender", "es", 7)
            .await
            .unwrap();
        let event = TranslationEvent::new(
            TranslationPlatform::Api,
            TranslationSourceType::Text,
            channel,
            "es",
            "en",
            TranslationValidationStatus::Accepted,
        );
        repo.create(&event).await.unwrap();
    }
    sqlx::raw_sql("
        UPDATE translation_history SET created_at = now() - interval '8 days' WHERE channel_id = 'old';
        UPDATE translation_speakers SET seen_at = now() - interval '8 days' WHERE channel_id = 'old';
        UPDATE translation_events SET created_at = now() - interval '8 days' WHERE channel_id = 'old';
    ").execute(&pool).await.unwrap();
    purge_expired(&pool, 7).await.unwrap();
    for (channel, count) in [("old", 0), ("recent", 1)] {
        assert_eq!(get_history(&pool, channel).await.unwrap().len(), count);
        assert_eq!(get_speakers(&pool, channel).await.unwrap().len(), count);
        assert_eq!(
            repo.recent_for_channel(channel, 10).await.unwrap().len(),
            count
        );
    }
}

#[tokio::test]
async fn discord_config_cannot_cross_guild_boundaries() {
    use legba::core::discord::channel_config::{get, set_enabled, upsert};
    let pool = test_pool().await;
    let channel = Uuid::new_v4().to_string();
    upsert(&pool, &channel, "a", true, "es", "ja", &[])
        .await
        .unwrap();
    assert!(get(&pool, &channel, "b").await.unwrap().is_none());
    assert!(!set_enabled(&pool, &channel, "b", false).await.unwrap());
    assert!(
        upsert(&pool, &channel, "b", false, "de", "pt", &[])
            .await
            .is_err()
    );
    let original = get(&pool, &channel, "a").await.unwrap().unwrap();
    assert!(original.translation_enabled);
    assert_eq!(original.lang_a, "es");
}

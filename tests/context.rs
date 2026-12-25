mod common;

use legba::core::{
    config::AppConfig,
    translation::{
        TranslationPlatform, TranslationRequest, TranslationSourceType, get_history, push_history,
        service::translate, update_speaker,
    },
};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

#[tokio::test]
async fn history_keeps_eight_pairs_and_returns_the_latest_five_in_order() {
    let pool = common::test_pool().await;
    let channel = uuid::Uuid::new_v4().to_string();
    for i in 0..12 {
        push_history(&pool, &channel, &i.to_string(), "reply")
            .await
            .unwrap();
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM translation_history WHERE channel_id = $1")
            .bind(&channel)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 8);
    let history = get_history(&pool, &channel).await.unwrap();
    assert_eq!(
        history
            .iter()
            .map(|pair| pair.user_msg.as_str())
            .collect::<Vec<_>>(),
        ["7", "8", "9", "10", "11"]
    );
}

#[tokio::test]
async fn context_respects_utf8_budget_retention_and_sender_scope() {
    let pool = common::test_pool().await;
    let server = MockServer::start().await;
    let config = AppConfig::from_pairs([
        ("AI_ENABLED", "true"),
        ("DATABASE_URL", "postgres://localhost/unused"),
        ("HISTORY_ENABLED", "true"),
        ("TRANSLATION_BASE_URL", server.uri().as_str()),
        ("TRANSLATION_API_KEY", "fixture"),
    ])
    .unwrap();
    let output = r#"{"translated":"Buenos días, ¿cómo estás?","source_lang":"en"}"#;
    Mock::given(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"choices":[{"message":{"content":output}}]})),
        )
        .expect(3)
        .mount(&server)
        .await;
    let channel = uuid::Uuid::new_v4().to_string();
    let req = TranslationRequest {
        text: "Good morning, how are you?".into(),
        lang_a: "en".into(),
        lang_b: "es".into(),
        extra_langs: vec![],
        channel_id: channel.clone(),
        user_id: Some("private-sender".into()),
        message_id: None,
        display_name: None,
        platform: TranslationPlatform::Api,
        source_type: TranslationSourceType::Text,
        db_context_timeout: None,
    };
    let days = config.retention_days;
    update_speaker(&pool, &channel, "private-sender", "es", days)
        .await
        .unwrap();
    update_speaker(&pool, &channel, "other", "ja", days)
        .await
        .unwrap();
    let seen = "SELECT seen_at::text FROM translation_speakers WHERE channel_id = $1 AND user_id = 'private-sender'";
    let before: String = sqlx::query_scalar(seen)
        .bind(&channel)
        .fetch_one(&pool)
        .await
        .unwrap();
    translate(&config, Some(&pool), &req).await.unwrap();
    let after: String = sqlx::query_scalar(seen)
        .bind(&channel)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(before, after);

    // The newest two pairs occupy exactly 4096 bytes, including both replies.
    let large = "🦀".repeat(1022);
    push_history(&pool, &channel, "excluded", "older")
        .await
        .unwrap();
    push_history(&pool, &channel, &large, "é").await.unwrap();
    push_history(&pool, &channel, "猫", "犬").await.unwrap();
    translate(&config, Some(&pool), &req).await.unwrap();

    for statement in [
        "UPDATE translation_history SET created_at = now() - ($2::float8 + 1) * interval '1 day' WHERE channel_id = $1",
        "UPDATE translation_speakers SET seen_at = now() - ($2::float8 + 1) * interval '1 day' WHERE channel_id = $1 AND user_id = 'private-sender'",
    ] {
        sqlx::query(statement)
            .bind(&channel)
            .bind(f64::from(days))
            .execute(&pool)
            .await
            .unwrap();
    }
    translate(&config, Some(&pool), &req).await.unwrap();

    let requests = server.received_requests().await.unwrap();
    for (index, request) in requests.iter().enumerate() {
        let body: Value = request.body_json().unwrap();
        let messages = body["messages"].as_array().unwrap();
        let system = messages[0]["content"].as_str().unwrap();
        assert_eq!(system.contains("Sender language hint: Spanish."), index < 2);
        assert!(!system.contains("Sender language hint: Japanese."));
        assert!(!body.to_string().contains("private-sender"));
        let turns: Vec<_> = messages
            .iter()
            .filter(|m| m["role"] != "system")
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        if index == 1 {
            assert_eq!(turns, [large.as_str(), "é", "猫", "犬", req.text.as_str()]);
        } else {
            assert_eq!(turns, [req.text.as_str()]);
        }
    }
}

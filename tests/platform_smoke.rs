//! Instantiate each platform combination with the real router and database.
//! No live bot, gateway connection or provider account is involved.
mod common;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use legba::{
    app::{AppState, build_router},
    core::{audio, config::AppConfig},
};
use serde_json::{Value, json};
use tower::ServiceExt;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path},
};

#[tokio::test]
async fn text_and_voice_work_in_all_platform_modes() {
    let db = common::test_pool().await;
    let mock = MockServer::start().await;
    for (route, response, times) in [
        ("/audio/transcriptions",ResponseTemplate::new(200).set_body_string("Hello world"),3),
        ("/chat/completions",ResponseTemplate::new(200).set_body_json(json!({"choices":[{"message":{"content":r#"{"translated":"Hola mundo","source_lang":"en"}"#}}]})),6)
    ] {
        Mock::given(method("POST")).and(path(route)).and(header("authorization","Bearer fixture"))
            .respond_with(response).expect(times).mount(&mock).await;
    }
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
    let encoded = STANDARD.encode(ogg);
    let endpoint = mock.uri();
    for (discord, telegram) in [(true, false), (false, true), (true, true)] {
        let cfg = AppConfig::from_pairs([
            ("DATABASE_URL", "postgres://localhost/unused"),
            ("DISCORD_BOT_TOKEN", if discord { "fixture" } else { "" }),
            ("TELEGRAM_BOT_TOKEN", if telegram { "fixture" } else { "" }),
            (
                "TELEGRAM_WEBHOOK_SECRET",
                if telegram { "fixture" } else { "" },
            ),
            ("TELEGRAM_ALLOWED_CHAT_IDS", "-42"),
            ("API_ADMIN_TOKEN", "operator"),
            ("AI_ENABLED", "true"),
            ("TRANSLATION_API_KEY", "fixture"),
            ("TRANSLATION_BASE_URL", endpoint.as_str()),
            ("WHISPER_BASE_URL", endpoint.as_str()),
        ])
        .unwrap();
        assert_eq!(cfg.discord_gateway_enabled, discord);
        assert_eq!(cfg.telegram_bot_token.is_some(), telegram);
        let state = AppState::new(cfg, db.clone(), None).unwrap();
        assert_eq!(state.discord.is_some(), discord);
        let app = build_router(state);
        for (route, body) in [
            (
                "translate",
                json!({"text":"Hello world","lang_a":"en","lang_b":"es"}),
            ),
            (
                "transcribe-live",
                json!({"audio_b64":encoded,"mime_type":"audio/ogg","lang_a":"en","lang_b":"es"}),
            ),
        ] {
            let request = Request::post(format!("/guilds/123/{route}"))
                .header("content-type", "application/json")
                .header("x-api-key", "operator")
                .body(Body::from(body.to_string()))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), 200);
            let result: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 16384).await.unwrap())
                    .unwrap();
            assert_eq!(result["translated"], "Hola mundo");
        }
        for route in ["plans", "agent", "audit", "ai/analyze-audit"] {
            let req = Request::post(format!("/guilds/123/{route}"))
                .header("x-api-key", "operator")
                .body(Body::empty())
                .unwrap();
            assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 404);
        }
    }
}

#[tokio::test]
async fn upgrade_keeps_existing_platform_settings_and_history() {
    use sqlx::Executor;
    // Isolate the legacy schema from concurrent tests and roll back all DDL.
    let pool = common::test_pool().await;
    let mut tx = pool.begin().await.unwrap();
    let schema = format!("upgrade_{}", uuid::Uuid::new_v4().simple());
    tx.execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .unwrap();
    tx.execute(format!("SET LOCAL search_path = {schema}").as_str())
        .await
        .unwrap();
    let migrations = sqlx::migrate!("./migrations");
    for migration in migrations.iter() {
        if migration.version == 202612250001 {
            sqlx::raw_sql("INSERT INTO discord_channel_config(channel_id,guild_id,translation_enabled,lang_a,lang_b) VALUES ('1','2',true,'pt','ko');
                INSERT INTO telegram_chat_config(chat_id,lang_a,lang_b) VALUES (-42,'fr','de');
                INSERT INTO translation_history(channel_id,user_msg,bot_msg) VALUES ('1','hello','hola');")
                .execute(&mut *tx).await.unwrap();
        }
        sqlx::raw_sql(&migration.sql)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let preserved:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM discord_channel_config WHERE guild_id='2' AND translation_enabled AND lang_a='pt' AND lang_b='ko')
      AND EXISTS(SELECT 1 FROM telegram_chat_config WHERE chat_id=-42 AND lang_a='fr' AND lang_b='de')
      AND EXISTS(SELECT 1 FROM translation_history WHERE channel_id='1' AND bot_msg='hola')").fetch_one(&mut *tx).await.unwrap();
    assert!(preserved);
    let legacy_count:i64=sqlx::query_scalar("SELECT count(*) FROM translation_profiles WHERE conversation_id IN ('discord:1:2:1','telegram:-42') AND tone='legacy'").fetch_one(&mut *tx).await.unwrap();
    assert_eq!(legacy_count, 2);
    tx.rollback().await.unwrap();
}
#[tokio::test]
async fn fresh_install_only_creates_translation_tables() {
    let pool = common::test_pool().await;
    for name in [
        "guilds",
        "audit_logs",
        "plans",
        "planned_actions",
        "plan_execution_steps",
    ] {
        let found: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
            .bind(name)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(!found, "unexpected table {name}");
    }
}

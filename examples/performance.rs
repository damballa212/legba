//! Opt in only on an isolated PostgreSQL instance with pg_stat_statements preloaded.
//! Run this test binary alone to avoid counting queries from other tests.
#[path = "../tests/common/mod.rs"]
mod common;
use legba::core::{
    config::AppConfig,
    translation::{
        TranslationPlatform, TranslationRequest, TranslationSourceType, service::translate,
    },
};
use serde_json::{Value, json};
use std::time::Instant;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

fn p(values: &mut [u128], percent: usize) -> u128 {
    values.sort_unstable();
    values[(values.len() * percent).div_ceil(100) - 1]
}
async fn calls(pool: &sqlx::PgPool) -> i64 {
    sqlx::query_scalar("SELECT coalesce(sum(calls),0)::bigint FROM pg_stat_statements WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database()) AND query NOT LIKE '%pg_stat_statements%' AND query NOT IN ('SELECT 1','BEGIN','COMMIT')").fetch_one(pool).await.unwrap()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if std::env::var("QUIP_BENCHMARK").as_deref() != Ok("1") {
        panic!("Set QUIP_BENCHMARK=1 only on a disposable database");
    }
    let db = common::test_pool().await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&db)
        .await
        .unwrap();
    let mock = MockServer::start().await;
    let cfg = AppConfig::from_pairs([
        ("AI_ENABLED", "true"),
        ("DATABASE_URL", "postgres://localhost/unused"),
        ("HISTORY_ENABLED", "true"),
        ("TRANSLATION_BASE_URL", mock.uri().as_str()),
        ("TRANSLATION_API_KEY", "fixture"),
    ])
    .unwrap();
    let output = r#"{"translated":"Buenos días, ¿cómo estás?","source_lang":"en"}"#;
    Mock::given(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"choices":[{"message":{"content":output}}]})),
        )
        .expect(165)
        .mount(&mock)
        .await;
    for speakers in [0i32, 100, 1000] {
        let channel = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO translation_speakers(channel_id,user_id,lang,seen_at) SELECT $1,i::text,'fr',now() FROM generate_series(1,$2) i").bind(&channel).bind(speakers).execute(&db).await.unwrap();
        let req = TranslationRequest {
            text: "Good morning, how are you?".into(),
            lang_a: "en".into(),
            lang_b: "es".into(),
            extra_langs: vec![],
            channel_id: channel,
            user_id: Some("sender".into()),
            message_id: None,
            display_name: None,
            platform: TranslationPlatform::Api,
            source_type: TranslationSourceType::Text,
            db_context_timeout: None,
        };
        for _ in 0..5 {
            translate(&cfg, Some(&db), &req).await.unwrap();
        }
        let before = calls(&db).await;
        let (mut wait, mut elapsed) = (Vec::new(), Vec::new());
        for _ in 0..50 {
            let now = Instant::now();
            let conn = db.acquire().await.unwrap();
            wait.push(now.elapsed().as_micros());
            drop(conn);
            let now = Instant::now();
            let translated = translate(&cfg, Some(&db), &req).await.unwrap();
            elapsed.push(now.elapsed().as_micros());
            assert_eq!(translated.translated, "Buenos días, ¿cómo estás?");
            assert_eq!(translated.target_lang, "es");
        }
        let count = calls(&db).await - before;
        let requests = mock.received_requests().await.unwrap();
        let last = &requests[requests.len() - 50..];
        let bytes = last.iter().map(|r| r.body.len()).max().unwrap();
        let tokens = last
            .iter()
            .map(|r| {
                r.body_json::<Value>().unwrap()["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m["content"].as_str().unwrap().split_whitespace().count())
                    .sum::<usize>()
                    + output.split_whitespace().count()
            })
            .max()
            .unwrap();
        println!(
            "speakers={speakers} p50_us={} p95_us={} acquire95_us={} bytes={bytes} tokens={tokens} sql_per_message={:.2} calls=50 fallback=0 errors=0",
            p(&mut elapsed, 50),
            p(&mut elapsed, 95),
            p(&mut wait, 95),
            count as f64 / 50.
        );
    }
}
